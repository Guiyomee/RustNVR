import { Cpu, Download, Gpu, PlugZap, Plus, ScanSearch, Save, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { downloadAiModel, getAi, probeAi, setAi, testAi } from '../../api/endpoints'
import { useReadOnly } from '../../auth/AuthGate'
import { useCapability, useIsDemo, useLive } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { formatBytes, formatPercent } from '../../lib/format'
import { gpuStatusHelp, gpuStatusLabel } from '../../lib/gpu'
import { OBJECT_GROUPS, OTHER_OBJECTS, objectLabel } from '../../lib/objects'
import type { AiModel, AiSettings as Settings, AiTestResult, AiView, Coral, IntelChip, KnownPlate, NvidiaCard, OnnxDevice } from '../../types/api'
import { Button } from '../ui/Button'
import { Badge } from '../ui/Card'
import { ErrorState, LoadingState } from '../ui/States'
import { t } from '../../lib/i18n'
import { AiReplay } from './AiReplay'

const inputCls = 'mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent disabled:opacity-60'

type Kind = 'none' | 'onnx' | 'edgetpu' | 'http'

interface Form {
  kind: Kind
  model: string
  /** What computes the built-in recognition. */
  device: OnnxDevice
  /** Model and device of the Coral (kept apart from the ONNX model). */
  coralModel: string
  coralDevice: string
  url: string
  apiKeyEnv: string
  minScore: number
  labels: string[]
  maxPictures: string
  interval: string
  /** Seconds between the pictures of a long event; 0: off. */
  watch: number
  timeout: string
  keepPictures: boolean
  /** Read the plates of the vehicles recognized. */
  plates: boolean
  /** Plates known by their owner. */
  knownPlates: KnownPlate[]
  /** A higher confidence at night. */
  night: boolean
  nightScore: number
  /** The night follows the camera's measured night vision (else the hours). */
  nightVision: boolean
  nightFrom: string
  nightTo: string
}

function toForm(s: Settings): Form {
  const p = s.provider
  return {
    kind: !p ? 'none' : p.type === 'onnx' ? 'onnx' : p.type === 'edgetpu' ? 'edgetpu' : 'http',
    model: p?.type === 'onnx' ? p.model : '',
    device: p?.type === 'onnx' ? (p.device ?? 'auto') : 'auto',
    coralModel: p?.type === 'edgetpu' ? p.model : '',
    coralDevice: p?.type === 'edgetpu' ? (p.device ?? '') : '',
    url: p?.type === 'deepstack_http' ? p.url : '',
    apiKeyEnv: p?.type === 'deepstack_http' ? (p.api_key_env ?? '') : '',
    minScore: s.min_score,
    labels: s.labels,
    maxPictures: String(s.max_pictures),
    interval: String(s.interval_seconds),
    watch: s.watch_seconds ?? 0,
    timeout: String(s.timeout_seconds),
    keepPictures: s.keep_pictures ?? false,
    plates: s.plates ?? false,
    knownPlates: s.known_plates ?? [],
    night: Boolean(s.night),
    nightScore: s.night?.min_score ?? Math.min(0.95, s.min_score + 0.2),
    nightVision: s.night?.when === 'night_vision',
    nightFrom: s.night?.from ?? '20:00',
    nightTo: s.night?.to ?? '07:00',
  }
}

function toSettings(f: Form): Settings {
  const base = {
    min_score: f.minScore,
    labels: f.labels,
    max_pictures: Number(f.maxPictures),
    interval_seconds: Number(f.interval),
    watch_seconds: f.watch,
    timeout_seconds: Number(f.timeout),
    keep_pictures: f.keepPictures,
    plates: f.plates,
    known_plates: f.knownPlates.map((k) => ({ plate: k.plate.trim(), name: k.name.trim() })),
    night: f.night ? { min_score: f.nightScore, when: f.nightVision ? ('night_vision' as const) : ('hours' as const), from: f.nightFrom, to: f.nightTo } : null,
  }
  if (f.kind === 'onnx') return { ...base, provider: { type: 'onnx', model: f.model.trim(), ...(f.device === 'cpu' ? { device: 'cpu' as const } : {}) } }
  if (f.kind === 'edgetpu') return { ...base, provider: { type: 'edgetpu', model: f.coralModel.trim(), ...(f.coralDevice ? { device: f.coralDevice } : {}) } }
  if (f.kind === 'http') return { ...base, provider: { type: 'deepstack_http', url: f.url.trim(), ...(f.apiKeyEnv.trim() ? { api_key_env: f.apiKeyEnv.trim() } : {}) } }
  return base
}

/** A model already on the server, the most accurate one (the list goes from
 * the lightest to the most accurate); empty when none is downloaded. */
function downloadedModel(models: AiModel[]): string {
  return [...models].reverse().find((m) => m.downloaded)?.path ?? ''
}

const plateKey = (p: string) => p.toUpperCase().replace(/[^A-Z0-9]/g, '')

function problems(f: Form): string | null {
  const int = (v: string, min: number, max: number) => Number.isInteger(Number(v)) && Number(v) >= min && Number(v) <= max
  const keys = f.knownPlates.map((k) => plateKey(k.plate))
  if (keys.some((k) => k.length < 2 || k.length > 16)) return t('Plaque connue : 2 à 16 lettres ou chiffres.', 'Known plate: 2 to 16 letters or digits.')
  if (new Set(keys).size !== keys.length) return t('Plaque connue en double.', 'Known plate listed twice.')
  if (f.knownPlates.some((k) => !k.name.trim() || k.name.trim().length > 64)) return t('Chaque plaque connue a besoin d’un nom (64 caractères au plus).', 'Each known plate needs a name (64 characters at most).')
  if (f.kind === 'onnx' && !f.model.trim()) return t('Indiquez le fichier du modèle.', 'Enter the model file.')
  if (f.kind === 'edgetpu' && !f.coralModel.trim()) return t('Indiquez le fichier du modèle du Coral.', 'Enter the model file of the Coral.')
  if (f.kind === 'http' && !/^https?:\/\/.+/.test(f.url.trim())) return t('Adresse du serveur : http://… ou https://…', 'Server address: http://… or https://…')
  if (!int(f.maxPictures, 1, 20)) return t('Images par événement : entre 1 et 20.', 'Pictures per event: between 1 and 20.')
  if (!int(f.interval, 1, 60)) return t('Intervalle : entre 1 et 60 s.', 'Interval: between 1 and 60 s.')
  if (!int(f.timeout, 1, 120)) return t('Délai maximal : entre 1 et 120 s.', 'Timeout: between 1 and 120 s.')
  return null
}

/** Checks the server address typed in (not stored) with a test pattern. */
function ServerProbe({ url, apiKeyEnv, disabled }: { url: string; apiKeyEnv: string; disabled: boolean }) {
  const [busy, setBusy] = useState(false)
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null)
  // A new address: the previous answer no longer applies.
  useEffect(() => setResult(null), [url, apiKeyEnv])
  const urlOk = /^https?:\/\/.+/.test(url.trim())
  const run = async () => {
    setBusy(true)
    setResult(null)
    try {
      const r = await probeAi(url.trim(), apiKeyEnv.trim() || null)
      setResult(
        r.ok
          ? { ok: true, text: t(`Serveur trouvé, détection d’objets en état de marche (${r.ms} ms${r.device ? `, calcul : ${r.device}` : ''}).`, `Server found, object detection working (${r.ms} ms${r.device ? `, computing: ${r.device}` : ''}).`) }
          : { ok: false, text: r.error ?? t('Échec', 'Failed') },
      )
    } catch (e) {
      setResult({ ok: false, text: describeError(e) })
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="flex flex-wrap items-center gap-2 sm:col-span-2">
      <Button size="sm" icon={<PlugZap className="size-3.5" />} disabledReason={disabled ? t('Lecture seule', 'Read only') : !urlOk ? t('Adresse http://… ou https://… attendue', 'http://… or https://… address expected') : busy ? t('Test en cours… (jusqu’à 30 s au premier appel)', 'Testing… (up to 30 s on the first call)') : null} onClick={() => void run()}>
        {busy ? t('Test…', 'Testing…') : t('Tester l’adresse', 'Test the address')}
      </Button>
      {result ? (
        <span className={`text-xs ${result.ok ? 'text-ok' : 'text-err'}`}>{result.text}</span>
      ) : (
        <span className="text-xs text-muted">{t('Envoie une mire au serveur, sans rien enregistrer.', 'Sends a test pattern to the server, without saving anything.')}</span>
      )}
    </div>
  )
}

/** Graphics cards seen by RustNVR, and how to run the AI on one of them. */
function GpuPanel({ kind, active, device, onUseServer, disabled }: { kind: Kind; active: string | null; device: string | null | undefined; onUseServer: () => void; disabled: boolean }) {
  const all = useLive((s) => s.system?.gpus)
  const gpus = all ?? []
  const usable = gpus.some((g) => g.status === 'usable')
  // `device` is that of the provider running, not of the one chosen in the form.
  const serverRunning = active === 'deepstack_http'
  const onGpu = (serverRunning || active === 'onnx') && device != null && /gpu|cuda|directml|openvino|rocm/i.test(device) && !/indisponible|impossible/i.test(device)
  return (
    <div className="max-w-2xl space-y-3 rounded-md border border-line p-4 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <Gpu className="size-4 text-muted" aria-hidden />
        <span className="font-medium">{t('Cartes graphiques', 'Graphics cards')}</span>
        {onGpu && <Badge tone="ok">{t('IA sur GPU', 'AI on GPU')}</Badge>}
      </div>
      {all === undefined ? (
        <p className="text-xs text-muted">{t('Ce serveur ne signale pas ses cartes graphiques (version plus ancienne).', 'This server does not report its graphics cards (older version).')}</p>
      ) : gpus.length === 0 ? (
        <p className="text-xs text-muted">{t('Aucune carte graphique visible : machine virtuelle sans carte transmise (passthrough), ou système autre que Linux.', 'No graphics card visible: virtual machine without a passed-through card, or a system other than Linux.')}</p>
      ) : (
        <ul className="divide-y divide-line">
          {gpus.map((g) => {
            const help = gpuStatusHelp(g)
            return (
              <li key={g.id} className="space-y-0.5 py-2 first:pt-0 last:pb-0">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-medium">{g.name}</span>
                  <Badge tone={g.status === 'usable' ? 'ok' : g.status === 'display_only' ? 'neutral' : 'warn'}>{gpuStatusLabel(g)}</Badge>
                  {g.busy_percent !== null && <span className="tabular text-xs text-muted">{t('occupée à ', 'busy ')}{formatPercent(g.busy_percent)}</span>}
                </div>
                <p className="font-mono text-xs text-muted">
                  {[g.device, g.driver && t(`pilote ${g.driver}`, `driver ${g.driver}`)].filter(Boolean).join(' · ')}
                </p>
                {help && <p className="text-xs text-muted">{help}</p>}
              </li>
            )
          })}
        </ul>
      )}
      {kind === 'edgetpu' ? (
        <p className="text-xs text-muted">
          {t('Avec le Coral, l’IA ne passe pas par la carte graphique : elle reste libre pour les conversions vidéo (direct H.265 dans un navigateur, relecture, exports), réglage « Convertir sur la carte graphique quand c’est possible » de Paramètres → Réseau. Une puce graphique Intel peut aussi faire l’IA à la place du Coral (« Intégrée », réglage « Calcul »), plus lentement mais avec les modèles YOLOX, plus précis.', 'With the Coral, the AI does not use the graphics card: it stays free for video conversions (H.265 live view in a browser, playback, exports), setting « Convert on the graphics card when possible » in Settings → Network. An Intel graphics chip can also run the AI instead of the Coral (« Built-in », « Computing » setting), slower but with the YOLOX models, more accurate.')}
        </p>
      ) : (
      <p className="text-xs text-muted">
        {t('La reconnaissance intégrée calcule sur le processeur, ou sur la puce graphique d’un processeur Intel avec OpenVINO (choix « Calcul » plus bas). Pour une carte NVIDIA, il reste pour l’instant CodeProject.AI, qui n’est plus mis à jour depuis décembre 2024.', 'The built-in recognition computes on the processor, or on the graphics chip of an Intel processor with OpenVINO (« Computing » choice below). For an NVIDIA card, CodeProject.AI remains for now, no longer updated since December 2024.')}
      </p>
      )}
      {kind === 'http' && serverRunning && device && (
        <p className="text-xs">
          {t('Dernière analyse de CodeProject.AI : ', 'Last CodeProject.AI analysis: ')}
          <span className={onGpu ? 'font-medium text-ok' : 'font-medium'}>{device}</span>
          {!onGpu && t(' — vérifiez dans CodeProject.AI que le module de détection utilise la carte graphique.', ' — check in CodeProject.AI that the detection module uses the graphics card.')}
        </p>
      )}
      {kind === 'http' && serverRunning && !device && (
        <p className="text-xs text-muted">{t('Où CodeProject.AI calcule (CPU ou GPU) s’affichera après sa première analyse (bouton « Analyser » plus bas).', 'Where CodeProject.AI computes (CPU or GPU) will show after its first analysis (« Analyse » button below).')}</p>
      )}
      {kind === 'http' && !serverRunning && (
        <p className="text-xs text-warn">{t('CodeProject.AI n’est pas encore le fournisseur actif : indiquez l’adresse d’un serveur CodeProject.AI qui fonctionne, puis « Enregistrer et appliquer ».', 'CodeProject.AI is not the running provider yet: enter the address of a working CodeProject.AI server, then « Save and apply ».')}</p>
      )}
      {kind !== 'http' && kind !== 'edgetpu' && (
        <Button size="sm" icon={<Gpu className="size-3.5" />} disabledReason={disabled ? t('Lecture seule', 'Read only') : null} onClick={onUseServer}>
          {t('Carte NVIDIA : passer par CodeProject.AI', 'NVIDIA card: go through CodeProject.AI')}
        </Button>
      )}
      {kind !== 'http' && !usable && gpus.length > 0 && (
        <p className="text-xs text-muted">{t('Aucune carte n’est utilisable par RustNVR lui-même, mais CodeProject.AI peut tourner sur une autre machine ou dans un autre conteneur qui y a accès.', 'No card is usable by RustNVR itself, but CodeProject.AI can run on another machine or in another container that has access to one.')}</p>
      )}
    </div>
  )
}

function Status({ v }: { v: AiView }) {
  if (v.active) return <Badge tone="ok">{t('Active (', 'Active (')}{v.active === 'onnx' ? t('intégrée', 'built-in') : v.active === 'edgetpu' ? 'Coral' : 'CodeProject.AI'})</Badge>
  if (v.error) return <Badge tone="err">{t('Erreur', 'Error')}</Badge>
  return <Badge>{t('Désactivée', 'Off')}</Badge>
}

/** Choice of the objects to recognize, by family. */
function ObjectChoice({ value, onChange, disabled }: { value: string[]; onChange: (v: string[]) => void; disabled: boolean }) {
  const [others, setOthers] = useState(value.some((l) => OTHER_OBJECTS.includes(l)))
  const toggle = (label: string) => onChange(value.includes(label) ? value.filter((l) => l !== label) : [...value, label])
  const chip = (label: string) => (
    <label key={label} className={`inline-flex cursor-pointer items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs ${value.includes(label) ? 'border-accent bg-accent/15 text-fg' : 'border-line text-muted'} ${disabled ? 'pointer-events-none opacity-60' : ''}`}>
      <input type="checkbox" className="size-3.5 accent-accent" checked={value.includes(label)} disabled={disabled} onChange={() => toggle(label)} />
      {objectLabel(label)}
    </label>
  )
  return (
    <div className="space-y-2">
      {OBJECT_GROUPS.map((g) => (
        <div key={g.name}>
          <p className="mb-1 text-xs text-muted">{g.name}</p>
          <div className="flex flex-wrap gap-1.5">{g.labels.map(chip)}</div>
        </div>
      ))}
      <button type="button" className="text-xs text-accent hover:underline" onClick={() => setOthers(!others)}>
        {others ? t('Masquer les autres objets', 'Hide the other objects') : t(`Autres objets (${OTHER_OBJECTS.length})`, `Other objects (${OTHER_OBJECTS.length})`)}
      </button>
      {others && <div className="flex flex-wrap gap-1.5">{OTHER_OBJECTS.map(chip)}</div>}
      <p className="text-xs text-muted">
        {value.length === 0 ? t('Aucun objet coché : tous les objets reconnus sont gardés.', 'No object ticked: every recognized object is kept.') : t(`${value.length} objet(s) gardé(s). Chaque caméra peut en garder une partie (onglet Détection).`, `${value.length} object(s) kept. Each camera can keep some of them (Detection tab).`)}
      </p>
    </div>
  )
}

/** What the server knows of the Coral: runtime, devices plugged in. */
function CoralPanel({ v, device, disabled, onDevice }: { v: AiView; device: string; disabled: boolean; onDevice: (d: string) => void }) {
  const corals = v.corals ?? []
  const label = (c: Coral) => (c.bus === 'usb' ? 'Coral USB' : 'Coral PCIe')
  return (
    <div className="max-w-2xl space-y-3 rounded-md border border-line p-4 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <Cpu className="size-4 text-muted" aria-hidden />
        <span className="font-medium">{t('Google Coral (Edge TPU)', 'Google Coral (Edge TPU)')}</span>
        {v.edgetpu_runtime ? <Badge tone="ok">{t('Bibliothèques présentes', 'Libraries found')}</Badge> : <Badge tone="warn">{t('Bibliothèques absentes', 'Libraries missing')}</Badge>}
      </div>
      {v.edgetpu_runtime ? (
        <p className="break-all font-mono text-xs text-muted">{v.edgetpu_runtime}</p>
      ) : (
        <p className="text-xs text-warn">
          {v.edgetpu_runtime_error}
          {t(' — TensorFlow Lite et libedgetpu sont livrés avec l’archive Debian / Proxmox et l’image Docker ; installé autrement : voir docs/AI.md, « Google Coral ».', ' — TensorFlow Lite and libedgetpu ship with the Debian / Proxmox archive and the Docker image; installed another way: see docs/AI.md, « Google Coral ».')}
        </p>
      )}
      {corals.length === 0 ? (
        <p className="text-xs text-muted">{t('Aucun Coral visible : branché ? Dans un conteneur ou un LXC, /dev/bus/usb (USB) ou /dev/apex_0 (PCIe) doivent y être transmis.', 'No Coral visible: plugged in? In a container or LXC, /dev/bus/usb (USB) or /dev/apex_0 (PCIe) must be passed through.')}</p>
      ) : (
        <ul className="divide-y divide-line">
          {corals.map((c) => (
            <li key={c.path} className="flex flex-wrap items-center gap-2 py-2 first:pt-0 last:pb-0">
              <span className="font-medium">{label(c)}</span>
              <Badge tone={c.accessible ? 'ok' : 'warn'}>{c.accessible ? t('utilisable', 'usable') : t('accès refusé', 'access denied')}</Badge>
              <span className="font-mono text-xs text-muted">{c.path}</span>
              {c.bus === 'usb' && !c.initialized && <span className="text-xs text-muted">{t('pas encore démarré : il changera d’identifiant USB (18d1:9302) à la première analyse, à transmettre aussi au conteneur ou LXC', 'not started yet: it will change USB id (18d1:9302) at the first analysis, to pass to the container or LXC too')}</span>}
              {!c.accessible && <span className="text-xs text-warn">{t('RustNVR ne peut pas l’ouvrir : droits (groupe plugdev, règle udev du paquet libedgetpu) ou périphérique non transmis.', 'RustNVR cannot open it: permissions (plugdev group, udev rule of the libedgetpu package) or device not passed through.')}</span>}
            </li>
          ))}
        </ul>
      )}
      <label className="block max-w-xs">
        {t('Coral à utiliser', 'Coral to use')}
        <select className={inputCls} value={device} disabled={disabled} onChange={(e) => onDevice(e.target.value)}>
          <option value="">{t('Le premier trouvé', 'The first found')}</option>
          <option value="usb">{t('USB', 'USB')}</option>
          <option value="usb:1">{t('USB, le deuxième', 'USB, the second one')}</option>
          <option value="pci">{t('PCIe / M.2', 'PCIe / M.2')}</option>
          <option value="cpu">{t('Aucun : processeur (essai, modèle sans _edgetpu)', 'None: processor (test, model without _edgetpu)')}</option>
          {!['', 'usb', 'usb:1', 'pci', 'cpu'].includes(device) && <option value={device}>{device}</option>}
        </select>
      </label>
      <p className="text-xs text-muted">{t('Un Coral ne peut servir qu’à un seul programme à la fois : arrêtez Frigate ou CodeProject.AI s’ils l’utilisent.', 'A Coral can serve one program at a time only: stop Frigate or CodeProject.AI if they use it.')}</p>
    </div>
  )
}

/** Choice of a model the server can download: download it if needed, then use it. */
/** What computes the built-in recognition: the best that answers (an
 * NVIDIA card through CUDA, else the graphics chip of an Intel processor
 * through OpenVINO, both downloaded on demand, else the processor), or the
 * processor only. */
function ComputeChoice({ v, device, disabled, onChange, onDownloaded }: { v: AiView; device: OnnxDevice; disabled: boolean; onChange: (d: OnnxDevice) => void; onDownloaded: (m: AiModel) => void }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const ov = v.openvino
  if (!ov) return null
  const chip = v.intel_chip ?? null
  const update = v.openvino_update ?? false
  // Intel's driver is downloaded with OpenVINO when the machine has none.
  const withDriver = !ov.downloaded && chip?.driver === 'missing' && chip.branch !== null
  const download = async () => {
    setBusy(true)
    setError(null)
    try {
      onDownloaded(await downloadAiModel(ov.id))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const size = formatBytes(ov.bytes)
  const auto = device === 'auto'
  // Nothing to offer without an Intel chip, unless it is already downloaded.
  const offer = !ov.downloaded && (chip !== null || update)
  const label = busy
    ? t('Téléchargement…', 'Downloading…')
    : update
      ? t(`Mettre à jour OpenVINO et le pilote Intel (${size})`, `Update OpenVINO and the Intel driver (${size})`)
      : withDriver
        ? t(`Télécharger OpenVINO et le pilote Intel (${size})`, `Download OpenVINO and the Intel driver (${size})`)
        : t(`Télécharger OpenVINO (${size})`, `Download OpenVINO (${size})`)
  return (
    <fieldset className="max-w-xl space-y-2 rounded-md border border-line p-3 text-sm" disabled={disabled}>
      <legend className="px-1 font-medium">{t('Calcul', 'Computing')}</legend>
      <label className="flex items-start gap-2">
        <input type="radio" name="ai-device" className="mt-1 accent-accent" checked={auto} onChange={() => onChange('auto')} />
        <span>
          {t('Automatique (conseillé)', 'Automatic (recommended)')}
          <span className="block text-xs text-muted">{t('Une carte NVIDIA (CUDA téléchargé ci-dessous), sinon la puce graphique Intel (6e génération et plus, OpenVINO téléchargé ci-dessous), dès qu’elle est prête : plus rapide, et le processeur reste libre. Sinon, ou si la carte ne répond plus, le processeur.', 'An NVIDIA card (CUDA downloaded below), else the Intel graphics chip (6th generation and later, OpenVINO downloaded below), as soon as it is ready: faster, and the processor stays free. Otherwise, or if the card stops answering, the processor.')}</span>
        </span>
      </label>
      <label className="flex items-start gap-2">
        <input type="radio" name="ai-device" className="mt-1 accent-accent" checked={device === 'cpu'} onChange={() => onChange('cpu')} />
        <span>
          {t('Processeur seulement', 'Processor only')}
          <span className="block text-xs text-muted">{t('Par exemple pour laisser la puce aux conversions vidéo.', 'For instance to leave the chip to the video conversions.')}</span>
        </span>
      </label>
      {offer && (
        <div className="space-y-1 rounded-md bg-bg-2 p-2">
          {update && <p className="text-xs text-warn">{t('Une version plus récente d’OpenVINO ou du pilote Intel accompagne cette version de RustNVR ; l’ancienne continue de servir en attendant.', 'A newer OpenVINO or Intel driver comes with this version of RustNVR; the older one keeps working meanwhile.')}</p>}
          <div className="flex flex-wrap items-center gap-2">
            <Button size="sm" icon={<Download className="size-3.5" />} disabledReason={disabled ? t('Lecture seule', 'Read only') : busy ? t('Téléchargement en cours…', 'Downloading…') : null} onClick={() => void download()}>
              {label}
            </Button>
          </div>
          <p className="text-xs text-muted">{ov.hint}</p>
          <p className="text-xs text-muted">{t('Licence ', 'Licence ')}{ov.license}{withDriver || update ? t(' · paquets officiels d’Intel et Microsoft (PyPI) et d’Intel (GitHub), vérifiés par leur empreinte SHA-256, rangés dans le dossier de données : rien n’est installé dans le système.', ' · official packages of Intel and Microsoft (PyPI) and of Intel (GitHub), checked by their SHA-256 fingerprint, kept in the data folder: nothing is installed in the system.') : t(' · paquet officiel d’Intel et Microsoft (PyPI), vérifié par son empreinte SHA-256.', ' · official package of Intel and Microsoft (PyPI), checked by its SHA-256 fingerprint.')}</p>
        </div>
      )}
      {auto && !v.cuda?.downloaded && <ChipState chip={chip} asked={ov.downloaded} />}
      <CudaOffer v={v} disabled={disabled} onDownloaded={onDownloaded} />
      {v.device_restart_needed && <p className="text-xs text-warn">{t('Redémarrez RustNVR pour passer le calcul sur la puce graphique.', 'Restart RustNVR to move computing to the graphics chip.')}</p>}
      {error && <p className="text-xs text-err">{error}</p>}
    </fieldset>
  )
}

/** The CUDA package for an NVIDIA card: offered when a card is seen (or
 * once downloaded), with what stands between the card and the recognition. */
function CudaOffer({ v, disabled, onDownloaded }: { v: AiView; disabled: boolean; onDownloaded: (m: AiModel) => void }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const cuda = v.cuda
  const card = v.nvidia_card ?? null
  const update = v.cuda_update ?? false
  if (!cuda || (!card && !cuda.downloaded && !update)) return null
  const download = async () => {
    setBusy(true)
    setError(null)
    try {
      onDownloaded(await downloadAiModel(cuda.id))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const size = formatBytes(cuda.bytes)
  return (
    <div className="space-y-1 rounded-md bg-bg-2 p-2">
      <p className="text-xs font-medium">{t('Carte NVIDIA', 'NVIDIA card')}</p>
      {!cuda.downloaded && (
        <>
          {update && <p className="text-xs text-warn">{t('Une version plus récente de CUDA accompagne cette version de RustNVR ; l’ancienne continue de servir en attendant.', 'A newer CUDA comes with this version of RustNVR; the older one keeps working meanwhile.')}</p>}
          <Button size="sm" icon={<Download className="size-3.5" />} disabledReason={disabled ? t('Lecture seule', 'Read only') : busy ? t('Téléchargement en cours…', 'Downloading…') : null} onClick={() => void download()}>
            {busy ? t('Téléchargement… (plusieurs minutes)', 'Downloading… (several minutes)') : update ? t(`Mettre à jour CUDA (${size})`, `Update CUDA (${size})`) : t(`Télécharger CUDA (${size})`, `Download CUDA (${size})`)}
          </Button>
          <p className="text-xs text-muted">{cuda.hint}</p>
          <p className="text-xs text-muted">{t('Licence ', 'Licence ')}{cuda.license}{t(' · paquets officiels de Microsoft et NVIDIA (PyPI), vérifiés par leur empreinte SHA-256, rangés dans le dossier de données : rien n’est installé dans le système.', ' · official packages of Microsoft and NVIDIA (PyPI), checked by their SHA-256 fingerprint, kept in the data folder: nothing is installed in the system.')}</p>
        </>
      )}
      <CardState card={card} asked={cuda.downloaded} />
      {error && <p className="text-xs text-err">{error}</p>}
    </div>
  )
}

/** What stands between the NVIDIA card and the recognition, in plain words. */
function CardState({ card, asked }: { card: NvidiaCard | null; asked: boolean }) {
  const warn = (fr: string, en: string) => <p className={`text-xs ${asked ? 'text-warn' : 'text-muted'}`}>{t(fr, en)}</p>
  if (!card) return warn('Aucune carte NVIDIA n’est visible par RustNVR : donnez-lui accès à /dev/nvidia* (Docker : gpus: all avec le NVIDIA Container Toolkit, LXC Proxmox : les périphériques nvidia), sinon le calcul reste sur le processeur.', 'No NVIDIA card is visible to RustNVR: give it access to /dev/nvidia* (Docker: gpus: all with the NVIDIA Container Toolkit, Proxmox LXC: the nvidia devices), otherwise computing stays on the processor.')
  if (!card.usable) return warn('Le pilote NVIDIA est chargé, mais RustNVR ne voit pas /dev/nvidiactl et /dev/nvidia0 : transmettez-les (Docker : gpus: all, LXC : les périphériques nvidia).', 'The NVIDIA driver is loaded, but RustNVR does not see /dev/nvidiactl and /dev/nvidia0: pass them (Docker: gpus: all, LXC: the nvidia devices).')
  if (!card.driver) return warn('Il manque le pilote NVIDIA (libcuda.so.1) à côté de RustNVR : installez le même pilote que l’hôte (580 ou plus récent), sans son module noyau dans un LXC ; Docker le reçoit du NVIDIA Container Toolkit.', 'The NVIDIA driver (libcuda.so.1) is missing next to RustNVR: install the same driver as the host (580 or later), without its kernel module in an LXC; Docker gets it from the NVIDIA Container Toolkit.')
  return <p className="text-xs text-muted">{t('Carte NVIDIA prête (périphériques et pilote présents).', 'NVIDIA card ready (devices and driver present).')}</p>
}

/** What stands between the Intel chip and the recognition, in plain words. */
function ChipState({ chip, asked }: { chip: IntelChip | null; asked: boolean }) {
  const warn = (fr: string, en: string) => <p className={`text-xs ${asked ? 'text-warn' : 'text-muted'}`}>{t(fr, en)}</p>
  if (!chip) return warn('Aucune puce Intel n’est visible par RustNVR : donnez-lui accès à /dev/dri (Docker : devices, LXC Proxmox : dev0), sinon le calcul reste sur le processeur.', 'No Intel chip is visible to RustNVR: give it access to /dev/dri (Docker: devices, Proxmox LXC: dev0), otherwise computing stays on the processor.')
  if (!chip.usable) return warn(`RustNVR voit la puce Intel (${chip.pci_id}) mais n’a pas le droit de l’ouvrir : ajoutez-le au groupe render (Docker : group_add).`, `RustNVR sees the Intel chip (${chip.pci_id}) but may not open it: add it to the render group (Docker: group_add).`)
  if (chip.branch === null && chip.driver === 'missing') return warn(`Puce Intel ${chip.pci_id} inconnue du pilote d’Intel (antérieure à 2015, ou plus récente que cette version de RustNVR) : le calcul reste sur le processeur.`, `Intel chip ${chip.pci_id} unknown to Intel’s driver (older than 2015, or newer than this version of RustNVR): computing stays on the processor.`)
  if (!chip.opencl_loader) return warn('Il manque le chargeur OpenCL sur cette machine : apt install ocl-icd-libopencl1 (déjà là avec FFmpeg en général).', 'The OpenCL loader is missing on this machine: apt install ocl-icd-libopencl1 (usually there with FFmpeg).')
  const generation = chip.branch === 'legacy' ? t('6e à 11e génération', '6th to 11th generation') : chip.branch === 'current' ? t('12e génération et plus', '12th generation and later') : ''
  const from = chip.driver === 'system' ? t('pilote d’Intel de la machine', 'Intel driver of the machine') : chip.driver === 'downloaded' ? t('pilote d’Intel téléchargé par RustNVR', 'Intel driver downloaded by RustNVR') : t('pilote d’Intel à télécharger', 'Intel driver to download')
  return <p className="text-xs text-muted">{t('Puce Intel ', 'Intel chip ')}{chip.pci_id}{generation ? ` (${generation})` : ''} · {from}</p>
}

function ModelPicker({ models, current, disabled, onDownloaded, onUse }: { models: AiModel[]; current: string; disabled: boolean; onDownloaded: (m: AiModel) => void; onUse: (path: string) => void }) {
  // The model in use, if it is one of the list; the lightest otherwise.
  const [id, setId] = useState(() => models.find((m) => m.path === current)?.id ?? models[0]?.id ?? '')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [done, setDone] = useState<string | null>(null)
  const m = models.find((x) => x.id === id)
  if (!m) return null
  const download = async () => {
    setBusy(true)
    setError(null)
    setDone(null)
    try {
      const r = await downloadAiModel(m.id)
      onDownloaded(r)
      onUse(r.path)
      setDone(t(`${r.name} téléchargé et vérifié. Cliquez sur « Enregistrer » pour l’utiliser.`, `${r.name} downloaded and checked. Click « Save » to use it.`))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="max-w-xl space-y-2 rounded-md border border-line p-3 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <select
          className="h-9 rounded-md border border-line bg-bg-2 px-2 text-sm"
          aria-label={t('Modèle', 'Model')}
          value={id}
          disabled={busy}
          onChange={(e) => {
            setId(e.target.value)
            setError(null)
            setDone(null)
          }}
        >
          {models.map((x) => (
            <option key={x.id} value={x.id}>
              {x.name} — {formatBytes(x.bytes)}
              {x.downloaded ? t(' (téléchargé)', ' (downloaded)') : ''}
            </option>
          ))}
        </select>
        {!m.downloaded ? (
          <Button icon={<Download className="size-4" />} disabledReason={disabled ? t('Lecture seule', 'Read only') : busy ? t('Téléchargement en cours…', 'Downloading…') : null} onClick={() => void download()}>
            {busy ? t('Téléchargement…', 'Downloading…') : t('Télécharger', 'Download')}
          </Button>
        ) : current === m.path ? (
          <Badge tone="ok">{t('Choisi', 'Chosen')}</Badge>
        ) : (
          <Button disabledReason={disabled ? t('Lecture seule', 'Read only') : null} onClick={() => onUse(m.path)}>
            {t('Utiliser ce modèle', 'Use this model')}
          </Button>
        )}
      </div>
      <p className="text-xs text-muted">{m.hint}</p>
      <p className="text-xs text-muted">
        {t('Licence ', 'Licence ')}{m.license}
        {m.downloaded ? t(` · sur le serveur : ${m.path}`, ` · on the server: ${m.path}`) : ''}
      </p>
      {done && <p className="text-xs text-ok">{done}</p>}
      {error && <p className="text-xs text-err">{error}</p>}
      <p className="text-xs text-muted">{t('Téléchargé par le serveur depuis la publication officielle du modèle (Internet nécessaire), puis vérifié par son empreinte SHA-256 avant d’être utilisé. Temps mesurés sur un cœur de processeur de bureau ; l’analyse n’a lieu que sur les images des mouvements détectés.', 'Downloaded by the server from the official release of the model (Internet needed), then checked by its SHA-256 fingerprint before use. Times measured on one core of a desktop processor; analysis only runs on the pictures of detected motion.')}</p>
    </div>
  )
}

/** Plate reading: the switch and the two plate models to download. */
function KnownPlates({ value, disabled, onChange }: { value: KnownPlate[]; disabled: boolean; onChange: (v: KnownPlate[]) => void }) {
  const set = (i: number, k: Partial<KnownPlate>) => onChange(value.map((p, j) => (j === i ? { ...p, ...k } : p)))
  return (
    <div className="space-y-2">
      <p className="font-medium">{t('Plaques connues', 'Known plates')}</p>
      <p className="text-xs text-muted">{t('Une plaque lue qui en fait partie s’affiche avec son nom (« AB-123-CD (Paul) »), dans l’événement, MQTT et les notifications.', 'A plate read that is one of them shows with its name (« AB-123-CD (Paul) »), in the event, MQTT and the notifications.')}</p>
      {value.map((k, i) => (
        <div key={i} className="flex flex-wrap items-center gap-2">
          <input aria-label={t('Plaque', 'Plate')} className="h-9 w-36 rounded-md border border-line bg-bg-2 px-2 font-mono text-sm uppercase" placeholder="AB-123-CD" maxLength={20} value={k.plate} disabled={disabled} onChange={(e) => set(i, { plate: e.target.value })} />
          <input aria-label={t('Nom', 'Name')} className="h-9 min-w-0 flex-1 rounded-md border border-line bg-bg-2 px-2 text-sm" placeholder={t('Voiture de Paul', 'Paul’s car')} maxLength={64} value={k.name} disabled={disabled} onChange={(e) => set(i, { name: e.target.value })} />
          <Button size="sm" variant="ghost" icon={<Trash2 className="size-4" />} disabledReason={disabled ? t('Lecture seule', 'Read only') : null} onClick={() => onChange(value.filter((_, j) => j !== i))}>
            {t('Retirer', 'Remove')}
          </Button>
        </div>
      ))}
      <Button size="sm" icon={<Plus className="size-4" />} disabledReason={disabled ? t('Lecture seule', 'Read only') : value.length >= 500 ? t('500 plaques au plus.', '500 plates at most.') : null} onClick={() => onChange([...value, { plate: '', name: '' }])}>
        {t('Ajouter une plaque', 'Add a plate')}
      </Button>
    </div>
  )
}

function PlateReading({ on, models, disabled, onChange, onDownloaded, known, onKnown }: { on: boolean; models: AiModel[]; disabled: boolean; onChange: (on: boolean) => void; onDownloaded: (m: AiModel) => void; known: KnownPlate[]; onKnown: (v: KnownPlate[]) => void }) {
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const missing = models.filter((m) => !m.downloaded)
  const download = async (m: AiModel) => {
    setBusy(m.id)
    setError(null)
    try {
      onDownloaded(await downloadAiModel(m.id))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(null)
    }
  }
  return (
    <div className="max-w-xl space-y-2 text-sm">
      <label className="flex items-start gap-2">
        <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={on} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
        <span>
          {t('Lire les plaques d’immatriculation', 'Read license plates')}
          <span className="block text-xs text-muted">
            {t(
              'Quand une voiture, un camion, un bus ou une moto est reconnu, RustNVR prend une image du flux principal et lit la plaque (deux petits modèles intégrés, quel que soit le fournisseur ci-dessus). La plaque s’affiche dans l’événement et se cherche dans Événements. Il faut une plaque d’au moins 60 pixels de large dans l’image : une caméra qui filme l’entrée de près. Une plaque n’est gardée que si chaque caractère est lu avec une grande confiance ; mieux vaut rien qu’une plaque fausse.',
              'When a car, truck, bus or motorcycle is recognized, RustNVR takes a picture of the main stream and reads the plate (two small built-in models, whatever the provider above). The plate shows in the event and can be searched in Events. The plate must be at least 60 pixels wide in the picture: a camera filming the entrance up close. A plate is kept only when every character is read with high confidence; better nothing than a wrong plate.',
            )}
          </span>
        </span>
      </label>
      {on && (
        <div className="ml-6 space-y-2">
          {models.map((m) => (
            <div key={m.id} className="rounded-md border border-line p-2">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="font-medium">
                  {m.name} <span className="text-xs font-normal text-muted">— {formatBytes(m.bytes)}</span>
                </span>
                {m.downloaded ? (
                  <Badge tone="ok">{t('Téléchargé', 'Downloaded')}</Badge>
                ) : (
                  <Button size="sm" icon={<Download className="size-3.5" />} disabledReason={disabled ? t('Lecture seule', 'Read only') : busy ? t('Téléchargement en cours…', 'Downloading…') : null} onClick={() => void download(m)}>
                    {busy === m.id ? t('Téléchargement…', 'Downloading…') : t('Télécharger', 'Download')}
                  </Button>
                )}
              </div>
              <p className="text-xs text-muted">{m.hint}</p>
              <p className="text-xs text-muted">{t('Licence ', 'Licence ')}{m.license}</p>
            </div>
          ))}
          {missing.length > 0 && <p className="text-xs text-warn">{t('Téléchargez les deux modèles : sans eux, aucune plaque n’est lue.', 'Download both models: without them, no plate is read.')}</p>}
          {error && <p className="text-xs text-err">{error}</p>}
          <KnownPlates value={known} disabled={disabled} onChange={onKnown} />
        </div>
      )}
    </div>
  )
}

/** Analyses a current picture of a camera and shows what the AI sees. */
function AiTest({ active }: { active: boolean }) {
  const cameras = useLive((s) => s.cameras).filter((c) => c.status === 'online')
  const [camera, setCamera] = useState('')
  const [busy, setBusy] = useState(false)
  const [result, setResult] = useState<AiTestResult | null>(null)
  const [error, setError] = useState<string | null>(null)
  const id = camera || cameras[0]?.id || ''
  const run = async () => {
    setBusy(true)
    setError(null)
    try {
      setResult(await testAi(id))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="space-y-3 rounded-md border border-line p-4">
      <div className="flex flex-wrap items-end gap-2">
        <label className="text-sm">
          <span className="text-xs text-muted">{t('Essayer sur une capture de', 'Try on a snapshot of')}</span>
          <select className={`${inputCls} w-48`} value={id} onChange={(e) => setCamera(e.target.value)}>
            {cameras.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        </label>
        <Button icon={<ScanSearch className="size-4" />} disabledReason={!active ? t('Enregistrez d’abord un fournisseur qui fonctionne.', 'First save a provider that works.') : !id ? t('Aucune caméra en ligne.', 'No camera online.') : busy ? t('Analyse en cours…', 'Analysing…') : null} onClick={() => void run()}>
          {t('Analyser', 'Analyse')}
        </Button>
      </div>
      {error && <p className="text-sm text-err">{error}</p>}
      {result && (
        <div className="grid gap-3 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
          <div className="relative overflow-hidden rounded bg-black">
            <img src={result.image} alt={t('Image analysée', 'Analysed picture')} className="w-full" />
            {result.objects.map((o, i) =>
              o.bbox ? (
                <div
                  key={i}
                  className={`pointer-events-none absolute rounded-sm border-2 ${o.kept ? 'border-ok' : 'border-muted/60 border-dashed'}`}
                  style={{ left: `${o.bbox[0] * 100}%`, top: `${o.bbox[1] * 100}%`, width: `${(o.bbox[2] - o.bbox[0]) * 100}%`, height: `${(o.bbox[3] - o.bbox[1]) * 100}%` }}
                >
                  <span className={`absolute -top-5 left-0 rounded px-1 text-[10px] font-semibold whitespace-nowrap ${o.kept ? 'bg-ok text-bg-2' : 'bg-black/70 text-muted'}`}>
                    {objectLabel(o.label)} {Math.round(o.score * 100)} %
                  </span>
                </div>
              ) : null,
            )}
          </div>
          <div className="text-sm">
            <p className="mb-2 text-xs text-muted">
              {t('Analyse en ', 'Analysed in ')}
              {result.ms}
              {t(' ms', ' ms')}
              {result.device && t(` · calcul : ${result.device}`, ` · computing: ${result.device}`)}
            </p>
            {result.objects.length === 0 ? (
              <p className="text-muted">{t('Rien de reconnu sur cette image.', 'Nothing recognized in this picture.')}</p>
            ) : (
              <ul className="space-y-1">
                {result.objects.map((o, i) => (
                  <li key={i} className={o.kept ? 'text-ok' : 'text-muted'}>
                    {objectLabel(o.label)} — {Math.round(o.score * 100)} %{o.zone ? ` (${o.zone})` : ''}{o.kept ? '' : t(' (écarté par les réglages)', ' (left out by the settings)')}
                  </li>
                ))}
              </ul>
            )}
          </div>
        </div>
      )}
    </div>
  )
}

/** Paramètres → Intelligence artificielle. */
export function AiSettings() {
  const demo = useIsDemo()
  const writable = useCapability('settings_write') === true
  const viewerReason = useReadOnly()
  const view = useAsync(() => (demo || !writable ? Promise.resolve(null) : getAi()), [demo, writable])
  const [saved, setSaved] = useState<AiView | null>(null)
  const [form, setForm] = useState<Form | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const v = saved ?? view.data
  useEffect(() => {
    if (v && form === null) setForm(toForm(v.settings))
  }, [v, form])

  if (demo) return <p className="px-5 py-4 text-sm text-muted">{t('Indisponible en mode démo.', 'Not available in demo mode.')}</p>
  if (!writable) return <p className="px-5 py-4 text-sm text-muted">{t("Ce serveur ne permet pas de modifier ces réglages depuis l'interface.", "This server does not allow changing these settings from the interface.")}</p>
  if (view.error && !v) return <ErrorState error={view.error} onRetry={view.reload} compact />
  if (!v || !form) return <LoadingState compact />

  const set = <K extends keyof Form>(k: K, value: Form[K]) => setForm({ ...form, [k]: value })
  const problem = problems(form)
  const changed = JSON.stringify(toSettings(form)) !== JSON.stringify(toSettings(toForm(v.settings)))
  const disabled = viewerReason !== null
  const save = async () => {
    setBusy(true)
    setError(null)
    try {
      const next = await setAi(toSettings(form))
      setSaved(next)
      setForm(toForm(next.settings))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-5 px-5 py-4">
      <div className="flex flex-wrap items-center gap-2 text-sm">
        {t('État : ', 'State: ')}<Status v={v} />
        {v.active && v.device && <span className="text-xs text-muted">{t('Calcul : ', 'Computing: ')}<span className="font-medium text-fg">{v.device}</span></span>}
        {v.error && <span className="text-xs text-err">{v.error}</span>}
        {v.active && (v.failures ?? 0) > 0 && (
          <span className="text-xs text-err">
            {t(`${v.failures} analyse(s) en échec de suite`, `${v.failures} analysis(es) failed in a row`)}
            {v.failure ? ` : ${v.failure}` : ''}
            {(v.failures ?? 0) >= 3 && t(' — signalé aux webhooks « IA en panne ».', ' — reported to the « AI failing » webhooks.')}
          </span>
        )}
        {!v.detection_ready && <span className="text-xs text-warn">{t('La reconnaissance nécessite la détection de mouvement (FFmpeg et base de données).', 'Recognition needs motion detection (FFmpeg and database).')}</span>}
      </div>

      <fieldset className="space-y-2 text-sm" disabled={disabled}>
        <legend className="mb-1 font-medium">{t('Fournisseur', 'Provider')}</legend>
        <label className="flex items-start gap-2">
          <input type="radio" name="ai-kind" className="mt-1 accent-accent" checked={form.kind === 'none'} onChange={() => set('kind', 'none')} />
          <span>{t('Désactivée', 'Off')}<span className="block text-xs text-muted">{t('Aucune reconnaissance : seule la détection de mouvement est utilisée.', 'No recognition: only motion detection is used.')}</span></span>
        </label>
        <label className={`flex items-start gap-2 ${v.onnx_available ? '' : 'opacity-50'}`}>
          <input type="radio" name="ai-kind" className="mt-1 accent-accent" disabled={!v.onnx_available} checked={form.kind === 'onnx'} onChange={() => setForm({ ...form, kind: 'onnx', model: form.model.trim() || downloadedModel(v.models) })} />
          <span>
            {t('Intégrée (recommandée)', 'Built-in (recommended)')}
            <span className="block text-xs text-muted">{v.onnx_available ? t('Modèle YOLOX exécuté par RustNVR, sans autre programme (≈ 40 à 400 ms par image selon le modèle).', 'YOLOX model run by RustNVR, no other program (≈ 40 to 400 ms per picture depending on the model).') : t('Absente de cette version de RustNVR (compilée sans la fonction « onnx »).', 'Missing from this build of RustNVR (compiled without the « onnx » feature).')}</span>
          </span>
        </label>
        {v.edgetpu_available !== undefined && (
          <label className={`flex items-start gap-2 ${v.edgetpu_available ? '' : 'opacity-50'}`}>
            <input
              type="radio"
              name="ai-kind"
              className="mt-1 accent-accent"
              disabled={!v.edgetpu_available}
              checked={form.kind === 'edgetpu'}
              onChange={() => setForm({ ...form, kind: 'edgetpu', coralModel: form.coralModel.trim() || downloadedModel(v.edgetpu_models ?? []) })}
            />
            <span>
              {t('Google Coral (Edge TPU)', 'Google Coral (Edge TPU)')}
              <span className="block text-xs text-muted">{v.edgetpu_available ? t('Modèle SSD exécuté par le Coral USB ou PCIe branché sur le serveur (≈ 10 ms par image, processeur libre), sans autre programme.', 'SSD model run by the USB or PCIe Coral plugged into the server (≈ 10 ms per picture, processor left free), no other program.') : t('Absente de cette version de RustNVR (compilée sans la fonction « edgetpu »).', 'Missing from this build of RustNVR (compiled without the « edgetpu » feature).')}</span>
            </span>
          </label>
        )}
        <label className="flex items-start gap-2">
          <input type="radio" name="ai-kind" className="mt-1 accent-accent" checked={form.kind === 'http'} onChange={() => set('kind', 'http')} />
          <span>CodeProject.AI / DeepStack<span className="block text-xs text-muted">{t('Serveur de reconnaissance installé à part, interrogé par HTTP. Plus mis à jour depuis décembre 2024 (DeepStack depuis 2022) : gardé pour ceux qui l’utilisent, l’intégrée est conseillée.', 'Recognition server installed separately, queried over HTTP. No longer updated since December 2024 (DeepStack since 2022): kept for those who use it, the built-in one is advised.')}</span></span>
        </label>
      </fieldset>

      <GpuPanel kind={form.kind} active={v.active} device={v.device} disabled={disabled} onUseServer={() => setForm({ ...form, kind: 'http', url: form.url || 'http://127.0.0.1:32168' })} />

      {form.kind === 'onnx' && (
        <div className="space-y-3">
          <ComputeChoice v={v} device={form.device} disabled={disabled} onChange={(d) => set('device', d)} onDownloaded={(m) => setSaved(m.id === 'cuda' ? { ...v, cuda: m } : { ...v, openvino: m })} />
          <ModelPicker
            models={v.models}
            current={form.model.trim()}
            disabled={disabled}
            onDownloaded={(m) => setSaved({ ...v, models: v.models.map((x) => (x.id === m.id ? m : x)) })}
            onUse={(path) => set('model', path)}
          />
          <label className="block max-w-xl text-sm">
            {t('Fichier du modèle (sur le serveur)', 'Model file (on the server)')}
            <input className={inputCls} value={form.model} disabled={disabled} placeholder={v.models[0]?.path ?? '/var/lib/rustnvr/models/yolox_nano.onnx'} onChange={(e) => set('model', e.target.value)} />
            <span className="mt-1 block text-xs text-muted">
              {t('Rempli par « Télécharger » ci-dessus, ou le chemin d’un autre modèle YOLOX au format ONNX (yolox_tiny…, licence Apache-2.0) : voir docs/AI.md.', 'Filled in by « Download » above, or the path of another YOLOX model in ONNX format (yolox_tiny…, Apache-2.0 licence): see docs/AI.md.')}
            </span>
          </label>
        </div>
      )}
      {form.kind === 'edgetpu' && (
        <div className="space-y-3">
          <CoralPanel v={v} device={form.coralDevice} disabled={disabled} onDevice={(d) => set('coralDevice', d)} />
          <ModelPicker
            models={v.edgetpu_models ?? []}
            current={form.coralModel.trim()}
            disabled={disabled}
            onDownloaded={(m) => setSaved({ ...v, edgetpu_models: (v.edgetpu_models ?? []).map((x) => (x.id === m.id ? m : x)) })}
            onUse={(path) => set('coralModel', path)}
          />
          <label className="block max-w-xl text-sm">
            {t('Fichier du modèle (sur le serveur)', 'Model file (on the server)')}
            <input className={inputCls} value={form.coralModel} disabled={disabled} placeholder={v.edgetpu_models?.[0]?.path ?? '/var/lib/rustnvr/models/ssdlite_mobiledet_coco_qat_postprocess_edgetpu.tflite'} onChange={(e) => set('coralModel', e.target.value)} />
            <span className="mt-1 block text-xs text-muted">
              {t('Rempli par « Télécharger » ci-dessus, ou le chemin d’un autre modèle SSD compilé pour l’Edge TPU (fichier _edgetpu.tflite, sorties TFLite_Detection_PostProcess) : voir docs/AI.md.', 'Filled in by « Download » above, or the path of another SSD model compiled for the Edge TPU (_edgetpu.tflite file, TFLite_Detection_PostProcess outputs): see docs/AI.md.')}
            </span>
          </label>
        </div>
      )}
      {form.kind === 'http' && (
        <div className="grid max-w-xl gap-3 sm:grid-cols-2">
          <label className="text-sm">
            {t('Adresse du serveur', 'Server address')}
            <input className={inputCls} value={form.url} disabled={disabled} placeholder="http://127.0.0.1:32168" onChange={(e) => set('url', e.target.value)} />
          </label>
          <label className="text-sm">
            {t("Clé d'API (variable d'environnement)", "API key (environment variable)")}
            <input className={inputCls} value={form.apiKeyEnv} disabled={disabled} placeholder="facultatif" onChange={(e) => set('apiKeyEnv', e.target.value)} />
          </label>
          <ServerProbe url={form.url} apiKeyEnv={form.apiKeyEnv} disabled={disabled} />
        </div>
      )}

      {form.kind !== 'none' && (
        <>
          <label className="block max-w-md text-sm">
            {t('Confiance minimale : ', 'Minimum confidence: ')}<span className="tabular text-fg">{Math.round(form.minScore * 100)} %</span>
            <input type="range" min={0.2} max={0.95} step={0.05} className="mt-1 w-full accent-accent" value={form.minScore} disabled={disabled} onChange={(e) => set('minScore', Number(e.target.value))} />
            <span className="block text-xs text-muted">{t('Plus haut : moins de fausses détections, mais des objets ratés. 50 % convient au modèle intégré.', 'Higher: fewer false detections, but missed objects. 50 % suits the built-in model.')}</span>
          </label>

          <div className="max-w-md space-y-2 text-sm">
            <label className="flex items-start gap-2">
              <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={form.night} disabled={disabled} onChange={(e) => set('night', e.target.checked)} />
              <span>
                {t('Plus exigeante la nuit', 'Stricter at night')}
                <span className="block text-xs text-muted">{t('En infrarouge, insectes, pluie et phares trompent plus souvent l’IA : une confiance plus haute la nuit.', 'In infrared light, insects, rain and headlights fool the AI more often: a higher confidence at night.')}</span>
              </span>
            </label>
            {form.night && (
              <div className="ml-6 space-y-2">
                <label className="block">
                  {t('Confiance minimale la nuit : ', 'Minimum confidence at night: ')}<span className="tabular text-fg">{Math.round(form.nightScore * 100)} %</span>
                  <input type="range" min={0.2} max={0.95} step={0.05} className="mt-1 w-full accent-accent" value={form.nightScore} disabled={disabled} onChange={(e) => set('nightScore', Number(e.target.value))} />
                </label>
                <fieldset className="space-y-1">
                  <legend className="sr-only">{t('Quand est-ce la nuit ?', 'When is it night?')}</legend>
                  <label className="flex items-start gap-2">
                    <input type="radio" name="ai-night-when" className="mt-0.5 accent-accent" checked={form.nightVision} disabled={disabled} onChange={() => set('nightVision', true)} />
                    <span>
                      {t('Quand la caméra passe en vision nocturne', 'When the camera switches to night vision')}
                      <span className="block text-xs text-muted">{t('Mesuré sur l’image de chaque caméra (noir et blanc). Les heures ci-dessous servent tant que ce n’est pas encore mesuré.', 'Measured on each camera’s picture (black and white). The hours below apply while it is not measured yet.')}</span>
                    </span>
                  </label>
                  <label className="flex items-start gap-2">
                    <input type="radio" name="ai-night-when" className="mt-0.5 accent-accent" checked={!form.nightVision} disabled={disabled} onChange={() => set('nightVision', false)} />
                    <span>
                      {t('Aux heures ci-dessous', 'During the hours below')}
                      <span className="block text-xs text-muted">{t('Les mêmes pour toutes les caméras (heure du serveur).', 'The same for every camera (server time).')}</span>
                    </span>
                  </label>
                </fieldset>
                <div className="flex flex-wrap items-center gap-2">
                  {t('De', 'From')}
                  <input type="time" aria-label={t('Début de la nuit', 'Start of the night')} className="h-8 rounded-md border border-line bg-bg-2 px-2" value={form.nightFrom} disabled={disabled} onChange={(e) => set('nightFrom', e.target.value)} />
                  {t('à', 'to')}
                  <input type="time" aria-label={t('Fin de la nuit', 'End of the night')} className="h-8 rounded-md border border-line bg-bg-2 px-2" value={form.nightTo} disabled={disabled} onChange={(e) => set('nightTo', e.target.value)} />
                </div>
              </div>
            )}
          </div>

          <div className="text-sm">
            <p className="mb-2 font-medium">{t('Objets à reconnaître', 'Objects to recognize')}</p>
            <ObjectChoice value={form.labels} onChange={(l) => set('labels', l)} disabled={disabled} />
          </div>

          <label className="flex max-w-xl items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={form.keepPictures} disabled={disabled} onChange={(e) => set('keepPictures', e.target.checked)} />
            <span>
              {t('Garder les images analysées', 'Keep the analysed pictures')}
              <span className="block text-xs text-muted">{t('Chaque image envoyée à l’IA, avec ce qu’elle y a trouvé, dans la destination par défaut (dossier .captures) : pour rejouer l’IA dessus ci-dessous et voir si elle détecte bien. Supprimées avec les vidéos (même nombre de jours). Quelques Mo par jour et par caméra.', 'Every picture sent to the AI, with what it found, in the default destination (.captures folder): to replay the AI on them below and see whether it detects well. Deleted with the videos (same number of days). A few MB per day and camera.')}</span>
            </span>
          </label>

          {v.onnx_available && v.plate_models && v.plate_models.length > 0 && (
            <PlateReading
              on={form.plates}
              models={v.plate_models}
              disabled={disabled}
              onChange={(on) => set('plates', on)}
              onDownloaded={(m) => setSaved({ ...v, plate_models: (v.plate_models ?? []).map((x) => (x.id === m.id ? m : x)) })}
              known={form.knownPlates}
              onKnown={(k) => set('knownPlates', k)}
            />
          )}

          <label className="block max-w-xl text-sm">
            {t('Pendant un mouvement long', 'During a long motion')}
            <select className={`${inputCls} sm:w-72`} value={form.watch} disabled={disabled} onChange={(e) => set('watch', Number(e.target.value))}>
              {[...new Set([30, 60, 0, form.watch])].map((s) => (
                <option key={s} value={s}>
                  {s === 0 ? t('Ne plus regarder', 'Stop looking') : s === 30 ? t('Une image toutes les 30 s (conseillé)', 'One picture every 30 s (recommended)') : s % 60 === 0 ? t(`Une image toutes les ${s / 60} min`, `One picture every ${s / 60} min`) : t(`Une image toutes les ${s} s`, `One picture every ${s} s`)}
                </option>
              ))}
            </select>
            <span className="mt-1 block text-xs text-muted">{t('Pluie, vent ou phares peuvent faire durer un mouvement plusieurs minutes : l’IA continue de regarder pour reconnaître quelqu’un qui passe pendant ce temps. Environ 4 % d’un cœur par caméra concernée avec le modèle intégré, seulement tant que le mouvement dure.', 'Rain, wind or headlights can make a motion last for minutes: the AI keeps looking so as to recognize someone passing meanwhile. About 4 % of one core per camera concerned with the built-in model, only while the motion lasts.')}</span>
          </label>

          <details className="text-sm">
            <summary className="cursor-pointer text-muted">{t('Réglages avancés', 'Advanced settings')}</summary>
            <div className="mt-2 grid max-w-xl gap-3 sm:grid-cols-3">
              <label>
                {t('Images par événement', 'Pictures per event')}
                <input className={inputCls} inputMode="numeric" value={form.maxPictures} disabled={disabled} onChange={(e) => set('maxPictures', e.target.value)} />
              </label>
              <label>
                {t('Intervalle (s)', 'Interval (s)')}
                <input className={inputCls} inputMode="numeric" value={form.interval} disabled={disabled} onChange={(e) => set('interval', e.target.value)} />
              </label>
              <label>
                {t('Délai maximal (s)', 'Timeout (s)')}
                <input className={inputCls} inputMode="numeric" value={form.timeout} disabled={disabled} onChange={(e) => set('timeout', e.target.value)} />
              </label>
            </div>
            <p className="mt-1 max-w-xl text-xs text-muted">{t("La vignette est analysée 1 s après le début du mouvement, puis une nouvelle image à chaque intervalle tant que rien n'est reconnu, jusqu'au nombre d'images par événement ; ensuite, le réglage « Pendant un mouvement long ».", "The thumbnail is analysed 1 s after motion starts, then a new picture at each interval as long as nothing is recognized, up to the pictures per event; then, the « During a long motion » setting.")}</p>
          </details>
        </>
      )}

      {error && <p className="text-sm text-err">{error}</p>}
      <div className="flex flex-wrap items-center gap-3">
        <Button variant="primary" icon={<Save className="size-4" />} disabledReason={viewerReason ?? problem ?? (!changed ? t('Aucun changement.', 'No change.') : busy ? t('Application…', 'Applying…') : null)} onClick={() => void save()}>
          {t('Enregistrer et appliquer', 'Save and apply')}
        </Button>
        <span className="text-xs text-muted">{t('Appliqué sans redémarrage, dans ai.ui.toml (remplace la section [ai] de config.toml).', 'Applied without restart, in ai.ui.toml (replaces the [ai] section of config.toml).')}</span>
      </div>

      {form.kind !== 'none' && <AiTest active={v.active !== null} />}
      {form.kind !== 'none' && <AiReplay active={v.active !== null} />}
    </div>
  )
}
