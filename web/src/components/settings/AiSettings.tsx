import { Cpu, Download, Eye, Gpu, PlugZap, Plus, RefreshCw, ScanSearch, Save, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { downloadAiModel, getAi, probeAi, setAi, testAi, visionModels } from '../../api/endpoints'
import { useReadOnly } from '../../auth/AuthGate'
import { useCapability, useData, useIsDemo, useLive } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { formatBytes, formatPercent } from '../../lib/format'
import { gpuStatusHelp, gpuStatusLabel } from '../../lib/gpu'
import { OBJECT_GROUPS, OTHER_OBJECTS, objectLabel } from '../../lib/objects'
import { Link } from '../../lib/router'
import type { AiModel, AiSettings as Settings, AiTestResult, AiView, Coral, IntelChip, KnownPlate, NvidiaCard, OnnxDevice, VisionSettings } from '../../types/api'
import { Button } from '../ui/Button'
import { Badge } from '../ui/Card'
import { ErrorState, LoadingState } from '../ui/States'
import { t } from '../../lib/i18n'
import { AiReplay } from './AiReplay'
import { SaveBar } from '../ui/Unsaved'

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
  /** A closer look at small motion when the whole picture shows nothing. */
  zoom: boolean
  /** Recognize enrolled faces live on event pictures (`ai.faces`). */
  faces: boolean
  /** Plates known by their owner. */
  knownPlates: KnownPlate[]
  /** A higher confidence at night. */
  night: boolean
  nightScore: number
  /** The night follows the camera's measured night vision (else the hours). */
  nightVision: boolean
  nightFrom: string
  nightTo: string
  /** The vision language model (`ai.vision`). */
  vision: VisionForm
}

type VisionProvider = VisionSettings['provider']

interface VisionForm {
  on: boolean
  provider: VisionProvider
  url: string
  model: string
  /** A new key typed in; empty keeps the stored one. */
  key: string
  /** Remove the stored key. */
  clearKey: boolean
  keyEnv: string
  timeout: string
  prompt: string
  maxPerHour: string
  /** Ollama: minutes the model stays loaded. */
  keepAlive: string
}

/** Usual address and a model that sees pictures, per kind of service. */
const VISION_DEFAULTS: Record<VisionProvider, { url: string; model: string }> = {
  ollama: { url: 'http://127.0.0.1:11434', model: 'qwen2.5vl:7b' },
  openai: { url: 'https://api.openai.com/v1', model: 'gpt-4.1-mini' },
  anthropic: { url: '', model: 'claude-opus-5-5' },
}

function toVisionForm(v: VisionSettings | null | undefined): VisionForm {
  return {
    on: Boolean(v),
    provider: v?.provider ?? 'ollama',
    url: v?.url ?? '',
    model: v?.model ?? '',
    key: '',
    clearKey: false,
    keyEnv: v?.api_key_env ?? '',
    timeout: String(v?.timeout_seconds ?? 30),
    prompt: v?.prompt ?? '',
    maxPerHour: String(v?.max_per_hour ?? 60),
    keepAlive: String(v?.keep_alive_minutes ?? 30),
  }
}

function toVisionSettings(f: VisionForm): VisionSettings | null {
  if (!f.on) return null
  const key = f.clearKey ? '' : f.key.trim()
  return {
    provider: f.provider,
    ...(f.url.trim() ? { url: f.url.trim() } : {}),
    model: f.model.trim(),
    ...(key || f.clearKey ? { api_key: key } : {}),
    ...(f.keyEnv.trim() ? { api_key_env: f.keyEnv.trim() } : {}),
    timeout_seconds: Number(f.timeout),
    ...(f.prompt.trim() ? { prompt: f.prompt.trim() } : {}),
    max_per_hour: Number(f.maxPerHour),
    keep_alive_minutes: Number(f.keepAlive),
  }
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
    zoom: s.zoom ?? false,
    faces: s.faces ?? false,
    knownPlates: s.known_plates ?? [],
    night: Boolean(s.night),
    nightScore: s.night?.min_score ?? Math.min(0.95, s.min_score + 0.2),
    nightVision: s.night?.when === 'night_vision',
    nightFrom: s.night?.from ?? '20:00',
    nightTo: s.night?.to ?? '07:00',
    vision: toVisionForm(s.vision),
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
    zoom: f.zoom,
    faces: f.faces,
    known_plates: f.knownPlates.map((k) => ({ plate: k.plate.trim(), name: k.name.trim() })),
    night: f.night ? { min_score: f.nightScore, when: f.nightVision ? ('night_vision' as const) : ('hours' as const), from: f.nightFrom, to: f.nightTo } : null,
    vision: toVisionSettings(f.vision),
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
  if (keys.some((k) => k.length < 2 || k.length > 16)) return t('aiSettings.knownPlate2To16')
  if (new Set(keys).size !== keys.length) return t('aiSettings.knownPlateListedTwice')
  if (f.knownPlates.some((k) => !k.name.trim() || k.name.trim().length > 64)) return t('aiSettings.eachKnownPlateNeedsA')
  if (f.kind === 'onnx' && !f.model.trim()) return t('aiSettings.enterTheModelFile')
  if (f.kind === 'edgetpu' && !f.coralModel.trim()) return t('aiSettings.enterTheModelFileOf')
  if (f.kind === 'http' && !/^https?:\/\/.+/.test(f.url.trim())) return t('aiSettings.serverAddressHttpOrHttps')
  if (!int(f.maxPictures, 1, 20)) return t('aiSettings.picturesPerEventBetween1')
  if (!int(f.interval, 1, 60)) return t('aiSettings.intervalBetween1And60')
  if (!int(f.timeout, 1, 120)) return t('aiSettings.timeoutBetween1And120')
  return null
}

/** What stops the vision settings from being saved; `stored` is the saved
 * model, whose key the server keeps for the same service and address. */
function visionProblem(f: VisionForm, stored: { settings: VisionSettings | null | undefined; keySet: boolean }): string | null {
  if (!f.on) return null
  const int = (v: string, min: number, max: number) => Number.isInteger(Number(v)) && Number(v) >= min && Number(v) <= max
  const model = f.model.trim()
  if (!model || model.length > 200) return t('aiSettings.visionEnterAModel')
  if (f.url.trim() && !/^https?:\/\/[^\s@]+$/.test(f.url.trim())) return t('aiSettings.visionAddressHttp')
  if (f.key.trim() && f.keyEnv.trim()) return t('aiSettings.visionKeyOrVariable')
  if (!int(f.timeout, 1, 300)) return t('aiSettings.visionTimeout1To300')
  if (!int(f.maxPerHour, 0, 10000)) return t('aiSettings.visionPerHour0To10000')
  if (!int(f.keepAlive, 0, 1440)) return t('aiSettings.visionKeepAlive0To1440')
  if (f.prompt.trim().length > 2000) return t('aiSettings.visionPrompt2000')
  if (f.provider === 'anthropic' && !f.keyEnv.trim() && !f.key.trim() && (f.clearKey || !keyKept(f, stored))) return t('aiSettings.visionClaudeNeedsAKey')
  return null
}

/** The server keeps its stored key: same service, same address, no variable. */
function keyKept(f: VisionForm, stored: { settings: VisionSettings | null | undefined; keySet: boolean }): boolean {
  const old = stored.settings
  if (!stored.keySet || !old || f.keyEnv.trim()) return false
  const base = (p: VisionProvider, url: string | null | undefined) => (url?.trim() || VISION_DEFAULTS[p].url).replace(/\/+$/, '')
  return old.provider === f.provider && base(old.provider, old.url) === base(f.provider, f.url)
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
          ? { ok: true, text: r.device ? t('aiSettings.serverFoundObjectDetectionWorking', { ms: r.ms, device: r.device }) : t('aiSettings.serverFoundObjectDetectionWorking2', { ms: r.ms }) }
          : { ok: false, text: r.error ?? t('aiSettings.failed') },
      )
    } catch (e) {
      setResult({ ok: false, text: describeError(e) })
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="flex flex-wrap items-center gap-2 sm:col-span-2">
      <Button size="sm" icon={<PlugZap className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : !urlOk ? t('aiSettings.httpOrHttpsAddressExpected') : busy ? t('aiSettings.testingUpTo30S') : null} onClick={() => void run()}>
        {busy ? t('aiSettings.testing') : t('aiSettings.testTheAddress')}
      </Button>
      {result ? (
        <span className={`text-xs ${result.ok ? 'text-ok' : 'text-err'}`}>{result.text}</span>
      ) : (
        <span className="text-xs text-muted">{t('aiSettings.sendsATestPatternTo')}</span>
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
        <span className="font-medium">{t('aiSettings.graphicsCards')}</span>
        {onGpu && <Badge tone="ok">{t('aiSettings.aIOnGPU')}</Badge>}
      </div>
      {all === undefined ? (
        <p className="text-xs text-muted">{t('aiSettings.thisServerDoesNotReport')}</p>
      ) : gpus.length === 0 ? (
        <p className="text-xs text-muted">{t('aiSettings.noGraphicsCardVisibleVirtual')}</p>
      ) : (
        <ul className="divide-y divide-line">
          {gpus.map((g) => {
            const help = gpuStatusHelp(g)
            return (
              <li key={g.id} className="space-y-0.5 py-2 first:pt-0 last:pb-0">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-medium">{g.name}</span>
                  <Badge tone={g.status === 'usable' ? 'ok' : g.status === 'display_only' ? 'neutral' : 'warn'}>{gpuStatusLabel(g)}</Badge>
                  {g.busy_percent !== null && <span className="tabular text-xs text-muted">{t('aiSettings.busy')}{formatPercent(g.busy_percent)}</span>}
                </div>
                <p className="font-mono text-xs text-muted">
                  {[g.device, g.driver && t('aiSettings.driverDriver', { driver: g.driver })].filter(Boolean).join(' · ')}
                </p>
                {help && <p className="text-xs text-muted">{help}</p>}
              </li>
            )
          })}
        </ul>
      )}
      {kind === 'edgetpu' ? (
        <p className="text-xs text-muted">
          {t('aiSettings.withTheCoralTheAI')}
        </p>
      ) : (
      <p className="text-xs text-muted">
        {t('aiSettings.theBuiltInRecognitionComputes')}
      </p>
      )}
      {kind === 'http' && serverRunning && device && (
        <p className="text-xs">
          {t('aiSettings.lastCodeProjectAIAnalysis')}
          <span className={onGpu ? 'font-medium text-ok' : 'font-medium'}>{device}</span>
          {!onGpu && t('aiSettings.checkInCodeProjectAIThat')}
        </p>
      )}
      {kind === 'http' && serverRunning && !device && (
        <p className="text-xs text-muted">{t('aiSettings.whereCodeProjectAIComputesCPU')}</p>
      )}
      {kind === 'http' && !serverRunning && (
        <p className="text-xs text-warn">{t('aiSettings.codeProjectAIIsNotThe')}</p>
      )}
      {kind !== 'http' && kind !== 'edgetpu' && (
        <Button size="sm" icon={<Gpu className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : null} onClick={onUseServer}>
          {t('aiSettings.nVIDIACardGoThroughCodeProject')}
        </Button>
      )}
      {kind !== 'http' && !usable && gpus.length > 0 && (
        <p className="text-xs text-muted">{t('aiSettings.noCardIsUsableBy')}</p>
      )}
    </div>
  )
}

function Status({ v }: { v: AiView }) {
  if (v.active) return <Badge tone="ok">{t('aiSettings.active')}{v.active === 'onnx' ? t('aiSettings.builtIn') : v.active === 'edgetpu' ? 'Coral' : 'CodeProject.AI'})</Badge>
  if (v.error) return <Badge tone="err">{t('aiSettings.error')}</Badge>
  return <Badge>{t('common.off')}</Badge>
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
        {others ? t('aiSettings.hideTheOtherObjects') : t('aiSettings.otherObjectsOTHEROBJECTS', { OTHER_OBJECTS: OTHER_OBJECTS.length })}
      </button>
      {others && <div className="flex flex-wrap gap-1.5">{OTHER_OBJECTS.map(chip)}</div>}
      <p className="text-xs text-muted">
        {value.length === 0 ? t('aiSettings.noObjectTickedEveryRecognized') : t('aiSettings.countObjectSKeptEach', { count: value.length })}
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
        <span className="font-medium">{t('aiSettings.googleCoralEdgeTPU')}</span>
        {v.edgetpu_runtime ? <Badge tone="ok">{t('aiSettings.librariesFound')}</Badge> : <Badge tone="warn">{t('aiSettings.librariesMissing')}</Badge>}
      </div>
      {v.edgetpu_runtime ? (
        <p className="break-all font-mono text-xs text-muted">{v.edgetpu_runtime}</p>
      ) : (
        <p className="text-xs text-warn">
          {v.edgetpu_runtime_error}
          {t('aiSettings.tensorFlowLiteAndLibedgetpuShip')}
        </p>
      )}
      {corals.length === 0 ? (
        <p className="text-xs text-muted">{t('aiSettings.noCoralVisiblePluggedIn')}</p>
      ) : (
        <ul className="divide-y divide-line">
          {corals.map((c) => (
            <li key={c.path} className="flex flex-wrap items-center gap-2 py-2 first:pt-0 last:pb-0">
              <span className="font-medium">{label(c)}</span>
              <Badge tone={c.accessible ? 'ok' : 'warn'}>{c.accessible ? t('aiSettings.usable') : t('aiSettings.accessDenied')}</Badge>
              <span className="font-mono text-xs text-muted">{c.path}</span>
              {c.bus === 'usb' && !c.initialized && <span className="text-xs text-muted">{t('aiSettings.notStartedYetItWill')}</span>}
              {!c.accessible && <span className="text-xs text-warn">{t('aiSettings.rustNVRCannotOpenItPermissions')}</span>}
            </li>
          ))}
        </ul>
      )}
      <label className="block max-w-xs">
        {t('aiSettings.coralToUse')}
        <select className={inputCls} value={device} disabled={disabled} onChange={(e) => onDevice(e.target.value)}>
          <option value="">{t('aiSettings.theFirstFound')}</option>
          <option value="usb">{t('aiSettings.uSB')}</option>
          <option value="usb:1">{t('aiSettings.uSBTheSecondOne')}</option>
          <option value="pci">{t('aiSettings.pCIeM2')}</option>
          <option value="cpu">{t('aiSettings.noneProcessorTestModelWithout')}</option>
          {!['', 'usb', 'usb:1', 'pci', 'cpu'].includes(device) && <option value={device}>{device}</option>}
        </select>
      </label>
      <p className="text-xs text-muted">{t('aiSettings.aCoralCanServeOne')}</p>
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
    ? t('aiSettings.downloading')
    : update
      ? t('aiSettings.updateOpenVINOAndTheIntel', { size })
      : withDriver
        ? t('aiSettings.downloadOpenVINOAndTheIntel', { size })
        : t('aiSettings.downloadOpenVINOSize', { size })
  return (
    <fieldset className="max-w-xl space-y-2 rounded-md border border-line p-3 text-sm" disabled={disabled}>
      <legend className="px-1 font-medium">{t('aiSettings.computing')}</legend>
      <label className="flex items-start gap-2">
        <input type="radio" name="ai-device" className="mt-1 accent-accent" checked={auto} onChange={() => onChange('auto')} />
        <span>
          {t('aiSettings.automaticRecommended')}
          <span className="block text-xs text-muted">{t('aiSettings.anNVIDIACardCUDADownloaded')}</span>
        </span>
      </label>
      <label className="flex items-start gap-2">
        <input type="radio" name="ai-device" className="mt-1 accent-accent" checked={device === 'cpu'} onChange={() => onChange('cpu')} />
        <span>
          {t('aiSettings.processorOnly')}
          <span className="block text-xs text-muted">{t('aiSettings.forInstanceToLeaveThe')}</span>
        </span>
      </label>
      {offer && (
        <div className="space-y-1 rounded-md bg-bg-2 p-2">
          {update && <p className="text-xs text-warn">{t('aiSettings.aNewerOpenVINOOrIntel')}</p>}
          <div className="flex flex-wrap items-center gap-2">
            <Button size="sm" icon={<Download className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : busy ? t('aiSettings.downloading2') : null} onClick={() => void download()}>
              {label}
            </Button>
          </div>
          <p className="text-xs text-muted">{ov.hint}</p>
          <p className="text-xs text-muted">{t('aiSettings.licence')}{ov.license}{withDriver || update ? t('aiSettings.officialPackagesOfIntelAnd') : t('aiSettings.officialPackageOfIntelAnd')}</p>
        </div>
      )}
      {auto && !v.cuda?.downloaded && <ChipState chip={chip} asked={ov.downloaded} />}
      <CudaOffer v={v} disabled={disabled} onDownloaded={onDownloaded} />
      {v.device_restart_needed && <p className="text-xs text-warn">{t('aiSettings.restartRustNVRToMoveComputing')}</p>}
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
      <p className="text-xs font-medium">{t('aiSettings.nVIDIACard')}</p>
      {!cuda.downloaded && (
        <>
          {update && <p className="text-xs text-warn">{t('aiSettings.aNewerCUDAComesWith')}</p>}
          <Button size="sm" icon={<Download className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : busy ? t('aiSettings.downloading2') : null} onClick={() => void download()}>
            {busy ? t('aiSettings.downloadingSeveralMinutes') : update ? t('aiSettings.updateCUDASize', { size }) : t('aiSettings.downloadCUDASize', { size })}
          </Button>
          <p className="text-xs text-muted">{cuda.hint}</p>
          <p className="text-xs text-muted">{t('aiSettings.licence')}{cuda.license}{t('aiSettings.officialPackagesOfMicrosoftAnd')}</p>
        </>
      )}
      <CardState card={card} asked={cuda.downloaded} />
      {error && <p className="text-xs text-err">{error}</p>}
    </div>
  )
}

/** What stands between the NVIDIA card and the recognition, in plain words. */
function CardState({ card, asked }: { card: NvidiaCard | null; asked: boolean }) {
  const warn = (text: string) => <p className={`text-xs ${asked ? 'text-warn' : 'text-muted'}`}>{text}</p>
  if (!card) return warn(t('aiSettings.noNVIDIACardIsVisible'))
  if (!card.usable) return warn(t('aiSettings.theNVIDIADriverIsLoaded'))
  if (!card.driver) return warn(t('aiSettings.theNVIDIADriverLibcudaSo'))
  return <p className="text-xs text-muted">{t('aiSettings.nVIDIACardReadyDevicesAnd')}</p>
}

/** What stands between the Intel chip and the recognition, in plain words. */
function ChipState({ chip, asked }: { chip: IntelChip | null; asked: boolean }) {
  const warn = (text: string) => <p className={`text-xs ${asked ? 'text-warn' : 'text-muted'}`}>{text}</p>
  if (!chip) return warn(t('aiSettings.noIntelChipIsVisible'))
  if (!chip.usable) return warn(t('aiSettings.rustNVRSeesTheIntelChip', { id: chip.pci_id }))
  if (chip.branch === null && chip.driver === 'missing') return warn(t('aiSettings.intelChipIdUnknownTo', { id: chip.pci_id }))
  if (!chip.opencl_loader) return warn(t('aiSettings.theOpenCLLoaderIsMissing'))
  const generation = chip.branch === 'legacy' ? t('aiSettings.t6thTo11thGeneration') : chip.branch === 'current' ? t('aiSettings.t12thGenerationAndLater') : ''
  const from = chip.driver === 'system' ? t('aiSettings.intelDriverOfTheMachine') : chip.driver === 'downloaded' ? t('aiSettings.intelDriverDownloadedByRustNVR') : t('aiSettings.intelDriverToDownload')
  return <p className="text-xs text-muted">{t('aiSettings.intelChip')}{chip.pci_id}{generation ? ` (${generation})` : ''} · {from}</p>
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
      setDone(t('aiSettings.nameDownloadedAndCheckedClick', { name: r.name }))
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
          aria-label={t('aiSettings.model')}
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
              {x.downloaded ? t('aiSettings.downloaded') : ''}
            </option>
          ))}
        </select>
        {!m.downloaded ? (
          <Button icon={<Download className="size-4" />} disabledReason={disabled ? t('common.readOnly') : busy ? t('aiSettings.downloading2') : null} onClick={() => void download()}>
            {busy ? t('aiSettings.downloading') : t('aiSettings.download')}
          </Button>
        ) : current === m.path ? (
          <Badge tone="ok">{t('aiSettings.chosen')}</Badge>
        ) : (
          <Button disabledReason={disabled ? t('common.readOnly') : null} onClick={() => onUse(m.path)}>
            {t('aiSettings.useThisModel')}
          </Button>
        )}
      </div>
      <p className="text-xs text-muted">{m.hint}</p>
      <p className="text-xs text-muted">
        {t('aiSettings.licence')}{m.license}
        {m.downloaded ? t('aiSettings.onTheServerPath', { path: m.path }) : ''}
      </p>
      {done && <p className="text-xs text-ok">{done}</p>}
      {error && <p className="text-xs text-err">{error}</p>}
      <p className="text-xs text-muted">{t('aiSettings.downloadedByTheServerFrom')}</p>
    </div>
  )
}

/** Paramètres → IA › Modèle de vision: the service, its model and key, the
 * prompt and the hourly limit. Cameras choose to use it in their settings. */
function VisionPanel({ f, v, disabled, onChange }: { f: VisionForm; v: AiView; disabled: boolean; onChange: (f: VisionForm) => void }) {
  const set = (patch: Partial<VisionForm>) => onChange({ ...f, ...patch })
  const kept = keyKept(f, { settings: v.settings.vision, keySet: v.vision_key_set === true })
  const provider = (p: VisionProvider) => {
    const known = Object.values(VISION_DEFAULTS).map((d) => d.model)
    set({ provider: p, url: '', model: !f.model.trim() || known.includes(f.model.trim()) ? VISION_DEFAULTS[p].model : f.model })
  }
  const online = f.provider !== 'ollama'
  return (
    <fieldset className="max-w-xl space-y-3 rounded-md border border-line p-3 text-sm" disabled={disabled}>
      <legend className="flex items-center gap-1.5 px-1 font-medium">
        <Eye className="size-4" />
        {t('aiSettings.visionTitle')}
      </legend>
      <p className="text-xs text-muted">{t('aiSettings.visionIntro')}</p>
      <label className="flex items-start gap-2">
        <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={f.on} onChange={(e) => set({ on: e.target.checked, model: f.model || VISION_DEFAULTS[f.provider].model })} />
        <span>
          {t('aiSettings.visionUse')}
          <span className="block text-xs text-muted">{t('aiSettings.visionUseHelp')}</span>
        </span>
      </label>
      {f.on && (
        <>
          <div className="flex flex-wrap items-center gap-2 text-xs">
            {v.vision_active ? <Badge tone="ok">{t('aiSettings.visionReady')}</Badge> : v.settings.vision ? <Badge tone="warn">{t('aiSettings.visionNotReady')}</Badge> : null}
            {v.vision_error && <span className="text-err">{v.vision_error}</span>}
          </div>
          <label className="block">
            {t('aiSettings.visionService')}
            <select className={inputCls} value={f.provider} onChange={(e) => provider(e.target.value as VisionProvider)}>
              <option value="ollama">{t('aiSettings.visionOllama')}</option>
              <option value="openai">{t('aiSettings.visionOpenai')}</option>
              <option value="anthropic">{t('aiSettings.visionAnthropic')}</option>
            </select>
          </label>
          {online && <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-xs text-warn">{t('aiSettings.visionPrivacy')}</p>}
          <div className="grid gap-3 sm:grid-cols-2">
            <label>
              {t('aiSettings.visionAddress')}
              <input className={inputCls} value={f.url} placeholder={VISION_DEFAULTS[f.provider].url || t('aiSettings.visionUsualAddress')} onChange={(e) => set({ url: e.target.value })} />
            </label>
            <ModelChoice f={f} disabled={disabled} onModel={(model) => set({ model })} />
          </div>
          <p className="text-xs text-muted">{f.provider === 'ollama' ? t('aiSettings.visionOllamaHelp') : f.provider === 'openai' ? t('aiSettings.visionOpenaiHelp') : t('aiSettings.visionAnthropicHelp')}</p>
          <div className="grid gap-3 sm:grid-cols-2">
            <label>
              {t('aiSettings.visionKey')}
              <input
                className={inputCls}
                type="password"
                autoComplete="new-password"
                value={f.key}
                disabled={disabled || f.clearKey}
                placeholder={kept && !f.clearKey ? t('aiSettings.visionKeyStored') : f.provider === 'ollama' ? t('aiSettings.visionKeyNone') : ''}
                onChange={(e) => set({ key: e.target.value })}
              />
            </label>
            <label>
              {t('aiSettings.visionKeyEnv')}
              <input className={inputCls} value={f.keyEnv} placeholder="RUSTNVR_VISION_KEY" onChange={(e) => set({ keyEnv: e.target.value })} />
            </label>
          </div>
          {v.vision_key_set && (
            <label className="flex items-center gap-2 text-xs">
              <input type="checkbox" className="size-4 accent-accent" checked={f.clearKey} onChange={(e) => set({ clearKey: e.target.checked, key: '' })} />
              {t('aiSettings.visionRemoveKey')}
            </label>
          )}
          <p className="text-xs text-muted">{t('aiSettings.visionKeyHelp')}</p>
          <label className="block">
            {t('aiSettings.visionPrompt')}
            <textarea className={`${inputCls} h-auto py-2`} rows={3} maxLength={2000} value={f.prompt} placeholder={t('aiSettings.visionPromptDefault')} onChange={(e) => set({ prompt: e.target.value })} />
            <span className="mt-1 block text-xs text-muted">{t('aiSettings.visionPromptHelp')}</span>
          </label>
          <div className="grid gap-3 sm:grid-cols-2">
            <label>
              {t('aiSettings.visionPerHour')}
              <input className={inputCls} inputMode="numeric" value={f.maxPerHour} onChange={(e) => set({ maxPerHour: e.target.value })} />
            </label>
            <label>
              {t('aiSettings.visionTimeout')}
              <input className={inputCls} inputMode="numeric" value={f.timeout} onChange={(e) => set({ timeout: e.target.value })} />
            </label>
          </div>
          <p className="text-xs text-muted">{t('aiSettings.visionPerHourHelp')}</p>
          {f.provider === 'ollama' && (
            <label className="block">
              {t('aiSettings.visionKeepAlive')}
              <input className={`${inputCls} sm:w-40`} inputMode="numeric" value={f.keepAlive} onChange={(e) => set({ keepAlive: e.target.value })} />
              <span className="mt-1 block text-xs text-muted">{t('aiSettings.visionKeepAliveHelp')}</span>
            </label>
          )}
        </>
      )}
    </fieldset>
  )
}

/** The « another model » entry of the list (never a model name). */
const OTHER_MODEL = '__other__'

/** The model of the vision service: chosen in the list the service gives
 * (« Charger la liste »), or typed in. */
function ModelChoice({ f, disabled, onModel }: { f: VisionForm; disabled: boolean; onModel: (m: string) => void }) {
  const [models, setModels] = useState<string[] | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [typing, setTyping] = useState(false)
  // Another service or address: its list is another. Ollama's is read
  // at once (local and free); the others on « Charger la liste ».
  useEffect(() => {
    setModels(null)
    setError(null)
    if (f.provider !== 'ollama' || disabled) return
    const id = setTimeout(() => void load(), 600)
    return () => clearTimeout(id)
  }, [f.provider, f.url, f.keyEnv])
  const load = async () => {
    setBusy(true)
    setError(null)
    try {
      const key = f.clearKey ? '' : f.key.trim()
      const r = await visionModels({
        provider: f.provider,
        url: f.url.trim() || null,
        ...(key ? { api_key: key } : {}),
        api_key_env: f.keyEnv.trim() || null,
      })
      setModels(r.models)
      setTyping(false)
      const first = r.models[0]
      if (first !== undefined && !r.models.includes(f.model.trim())) onModel(first)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const listed = models && models.length > 0 && !typing
  const options = listed ? (models.includes(f.model) || !f.model ? models : [f.model, ...models]) : []
  return (
    <div className="text-sm">
      {t('aiSettings.visionModel')}
      <div className="mt-1 flex gap-2">
        {listed ? (
          <select className={`${inputCls} mt-0`} value={f.model} disabled={disabled} onChange={(e) => (e.target.value === OTHER_MODEL ? setTyping(true) : onModel(e.target.value))}>
            {options.map((m) => (
              <option key={m} value={m}>
                {m}
              </option>
            ))}
            <option value={OTHER_MODEL}>{t('aiSettings.visionOtherModel')}</option>
          </select>
        ) : (
          <input className={`${inputCls} mt-0`} value={f.model} placeholder={VISION_DEFAULTS[f.provider].model} maxLength={200} disabled={disabled} onChange={(e) => onModel(e.target.value)} />
        )}
        <Button size="sm" icon={<RefreshCw className={`size-3.5 ${busy ? 'animate-spin' : ''}`} />} disabledReason={disabled ? t('common.readOnly') : busy ? t('aiSettings.visionLoadingModels') : null} onClick={() => void load()}>
          {t('aiSettings.visionLoadModels')}
        </Button>
      </div>
      {models && models.length === 0 && <p className="mt-1 text-xs text-warn">{t('aiSettings.visionNoModel')}</p>}
      {error && <p className="mt-1 text-xs text-err">{error}</p>}
    </div>
  )
}

/** Plate reading: the switch and the two plate models to download. */
function KnownPlates({ value, disabled, onChange }: { value: KnownPlate[]; disabled: boolean; onChange: (v: KnownPlate[]) => void }) {
  const set = (i: number, k: Partial<KnownPlate>) => onChange(value.map((p, j) => (j === i ? { ...p, ...k } : p)))
  return (
    <div className="space-y-2">
      <p className="font-medium">{t('aiSettings.knownPlates')}</p>
      <p className="text-xs text-muted">{t('aiSettings.aPlateReadThatIs')}</p>
      {value.map((k, i) => (
        <div key={i} className="flex flex-wrap items-center gap-2">
          <input aria-label={t('aiSettings.plate')} className="h-9 w-36 rounded-md border border-line bg-bg-2 px-2 font-mono text-sm uppercase" placeholder="AB-123-CD" maxLength={20} value={k.plate} disabled={disabled} onChange={(e) => set(i, { plate: e.target.value })} />
          <input aria-label={t('common.name')} className="h-9 min-w-0 flex-1 rounded-md border border-line bg-bg-2 px-2 text-sm" placeholder={t('aiSettings.paulsCar')} maxLength={64} value={k.name} disabled={disabled} onChange={(e) => set(i, { name: e.target.value })} />
          <Button size="sm" variant="ghost" icon={<Trash2 className="size-4" />} disabledReason={disabled ? t('common.readOnly') : null} onClick={() => onChange(value.filter((_, j) => j !== i))}>
            {t('aiSettings.remove')}
          </Button>
        </div>
      ))}
      <Button size="sm" icon={<Plus className="size-4" />} disabledReason={disabled ? t('common.readOnly') : value.length >= 500 ? t('aiSettings.t500PlatesAtMost') : null} onClick={() => onChange([...value, { plate: '', name: '' }])}>
        {t('aiSettings.addAPlate')}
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
          {t('aiSettings.readLicensePlates')}
          <span className="block text-xs text-muted">
            {t(
              'aiSettings.whenACarTruckBus',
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
                  <Badge tone="ok">{t('aiSettings.downloaded2')}</Badge>
                ) : (
                  <Button size="sm" icon={<Download className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : busy ? t('aiSettings.downloading2') : null} onClick={() => void download(m)}>
                    {busy === m.id ? t('aiSettings.downloading') : t('aiSettings.download')}
                  </Button>
                )}
              </div>
              <p className="text-xs text-muted">{m.hint}</p>
              <p className="text-xs text-muted">{t('aiSettings.licence')}{m.license}</p>
            </div>
          ))}
          {missing.length > 0 && <p className="text-xs text-warn">{t('aiSettings.downloadBothModelsWithoutThem')}</p>}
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
          <span className="text-xs text-muted">{t('aiSettings.tryOnASnapshotOf')}</span>
          <select className={`${inputCls} w-48`} value={id} onChange={(e) => setCamera(e.target.value)}>
            {cameras.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        </label>
        <Button icon={<ScanSearch className="size-4" />} disabledReason={!active ? t('aiSettings.firstSaveAProviderThat') : !id ? t('aiSettings.noCameraOnline') : busy ? t('aiSettings.analysing') : null} onClick={() => void run()}>
          {t('aiSettings.analyse')}
        </Button>
      </div>
      {error && <p className="text-sm text-err">{error}</p>}
      {result && (
        <div className="grid gap-3 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
          <div className="relative overflow-hidden rounded bg-black">
            <img src={result.image} alt={t('aiSettings.analysedPicture')} className="w-full" />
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
              {t('aiSettings.analysedIn')}
              {result.ms}
              {t('aiSettings.ms')}
              {result.device && t('aiSettings.computingDevice', { device: result.device })}
            </p>
            {result.objects.length === 0 ? (
              <p className="text-muted">{t('aiSettings.nothingRecognizedInThisPicture')}</p>
            ) : (
              <ul className="space-y-1">
                {result.objects.map((o, i) => (
                  <li key={i} className={o.kept ? 'text-ok' : 'text-muted'}>
                    {objectLabel(o.label)} — {Math.round(o.score * 100)} %{o.zone ? ` (${o.zone})` : ''}{o.kept ? '' : t('aiSettings.leftOutByTheSettings')}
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
  const { reloadCapabilities } = useData()
  const view = useAsync(() => (demo || !writable ? Promise.resolve(null) : getAi()), [demo, writable])
  const [saved, setSaved] = useState<AiView | null>(null)
  const [form, setForm] = useState<Form | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const v = saved ?? view.data
  useEffect(() => {
    if (v && form === null) setForm(toForm(v.settings))
  }, [v, form])

  if (demo) return <p className="px-5 py-4 text-sm text-muted">{t('common.notAvailableInDemoMode')}</p>
  if (!writable) return <p className="px-5 py-4 text-sm text-muted">{t('common.thisServerDoesNotAllow')}</p>
  if (view.error && !v) return <ErrorState error={view.error} onRetry={view.reload} compact />
  if (!v || !form) return <LoadingState compact />

  const set = <K extends keyof Form>(k: K, value: Form[K]) => setForm({ ...form, [k]: value })
  const problem = problems(form) ?? visionProblem(form.vision, { settings: v.settings.vision, keySet: v.vision_key_set === true })
  const changed = JSON.stringify(toSettings(form)) !== JSON.stringify(toSettings(toForm(v.settings)))
  const disabled = viewerReason !== null
  const save = async () => {
    setBusy(true)
    setError(null)
    try {
      const next = await setAi(toSettings(form))
      setSaved(next)
      setForm(toForm(next.settings))
      // AI turned on or off: the Events page's « Personne », « Véhicule »
      // and « Animal » filters follow without reloading the page.
      reloadCapabilities()
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-5 px-5 py-4">
      <div className="flex flex-wrap items-center gap-2 text-sm">
        {t('aiSettings.state')}<Status v={v} />
        {v.active && v.device && <span className="text-xs text-muted">{t('aiSettings.computing2')}<span className="font-medium text-fg">{v.device}</span></span>}
        {v.error && <span className="text-xs text-err">{v.error}</span>}
        {v.active === 'onnx' && v.device && /tract/i.test(v.device) && (
          <p className="basis-full text-xs text-warn">
            {t(
              'aiSettings.fallbackEngineTractONNXRuntime',
            )}
          </p>
        )}
        {v.active && (v.failures ?? 0) > 0 && (
          <span className="text-xs text-err">
            {t('aiSettings.failuresAnalysisEsFailedIn', { failures: v.failures })}
            {v.failure ? ` : ${v.failure}` : ''}
            {(v.failures ?? 0) >= 3 && t('aiSettings.reportedToTheAIFailing')}
          </span>
        )}
        {!v.detection_ready && <span className="text-xs text-warn">{t('aiSettings.recognitionNeedsMotionDetectionFFmpeg')}</span>}
      </div>

      <fieldset className="space-y-2 text-sm" disabled={disabled}>
        <legend className="mb-1 font-medium">{t('aiSettings.provider')}</legend>
        <label className="flex items-start gap-2">
          <input type="radio" name="ai-kind" className="mt-1 accent-accent" checked={form.kind === 'none'} onChange={() => set('kind', 'none')} />
          <span>{t('common.off')}<span className="block text-xs text-muted">{t('aiSettings.noRecognitionOnlyMotionDetection')}</span></span>
        </label>
        <label className={`flex items-start gap-2 ${v.onnx_available ? '' : 'opacity-50'}`}>
          <input type="radio" name="ai-kind" className="mt-1 accent-accent" disabled={!v.onnx_available} checked={form.kind === 'onnx'} onChange={() => setForm({ ...form, kind: 'onnx', model: form.model.trim() || downloadedModel(v.models) })} />
          <span>
            {t('aiSettings.builtInRecommended')}
            <span className="block text-xs text-muted">{v.onnx_available ? t('aiSettings.yOLOXModelRunByRustNVR') : t('aiSettings.missingFromThisBuildOf')}</span>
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
              {t('aiSettings.googleCoralEdgeTPU')}
              <span className="block text-xs text-muted">{v.edgetpu_available ? t('aiSettings.sSDModelRunByThe') : t('aiSettings.missingFromThisBuildOf2')}</span>
            </span>
          </label>
        )}
        <label className="flex items-start gap-2">
          <input type="radio" name="ai-kind" className="mt-1 accent-accent" checked={form.kind === 'http'} onChange={() => set('kind', 'http')} />
          <span>CodeProject.AI / DeepStack<span className="block text-xs text-muted">{t('aiSettings.recognitionServerInstalledSeparatelyQueried')}</span></span>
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
            {t('aiSettings.modelFileOnTheServer')}
            <input className={inputCls} value={form.model} disabled={disabled} placeholder={v.models[0]?.path ?? '/var/lib/rustnvr/models/yolox_nano.onnx'} onChange={(e) => set('model', e.target.value)} />
            <span className="mt-1 block text-xs text-muted">
              {t('aiSettings.filledInByDownloadAbove')}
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
            {t('aiSettings.modelFileOnTheServer')}
            <input className={inputCls} value={form.coralModel} disabled={disabled} placeholder={v.edgetpu_models?.[0]?.path ?? '/var/lib/rustnvr/models/ssdlite_mobiledet_coco_qat_postprocess_edgetpu.tflite'} onChange={(e) => set('coralModel', e.target.value)} />
            <span className="mt-1 block text-xs text-muted">
              {t('aiSettings.filledInByDownloadAbove2')}
            </span>
          </label>
        </div>
      )}
      {form.kind === 'http' && (
        <div className="grid max-w-xl gap-3 sm:grid-cols-2">
          <label className="text-sm">
            {t('aiSettings.serverAddress')}
            <input className={inputCls} value={form.url} disabled={disabled} placeholder="http://127.0.0.1:32168" onChange={(e) => set('url', e.target.value)} />
          </label>
          <label className="text-sm">
            {t('aiSettings.aPIKeyEnvironmentVariable')}
            <input className={inputCls} value={form.apiKeyEnv} disabled={disabled} placeholder="facultatif" onChange={(e) => set('apiKeyEnv', e.target.value)} />
          </label>
          <ServerProbe url={form.url} apiKeyEnv={form.apiKeyEnv} disabled={disabled} />
        </div>
      )}

      {form.kind !== 'none' && (
        <>
          <label className="block max-w-md text-sm">
            {t('aiSettings.minimumConfidence')}<span className="tabular text-fg">{Math.round(form.minScore * 100)} %</span>
            <input type="range" min={0.2} max={0.95} step={0.05} className="mt-1 w-full accent-accent" value={form.minScore} disabled={disabled} onChange={(e) => set('minScore', Number(e.target.value))} />
            <span className="block text-xs text-muted">{t('aiSettings.higherFewerFalseDetectionsBut')}</span>
          </label>

          <div className="max-w-md space-y-2 text-sm">
            <label className="flex items-start gap-2">
              <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={form.night} disabled={disabled} onChange={(e) => set('night', e.target.checked)} />
              <span>
                {t('aiSettings.stricterAtNight')}
                <span className="block text-xs text-muted">{t('aiSettings.inInfraredLightInsectsRain')}</span>
              </span>
            </label>
            {form.night && (
              <div className="ml-6 space-y-2">
                <label className="block">
                  {t('aiSettings.minimumConfidenceAtNight')}<span className="tabular text-fg">{Math.round(form.nightScore * 100)} %</span>
                  <input type="range" min={0.2} max={0.95} step={0.05} className="mt-1 w-full accent-accent" value={form.nightScore} disabled={disabled} onChange={(e) => set('nightScore', Number(e.target.value))} />
                </label>
                <fieldset className="space-y-1">
                  <legend className="sr-only">{t('aiSettings.whenIsItNight')}</legend>
                  <label className="flex items-start gap-2">
                    <input type="radio" name="ai-night-when" className="mt-0.5 accent-accent" checked={form.nightVision} disabled={disabled} onChange={() => set('nightVision', true)} />
                    <span>
                      {t('aiSettings.whenTheCameraSwitchesTo')}
                      <span className="block text-xs text-muted">{t('aiSettings.measuredOnEachCamerasPicture')}</span>
                    </span>
                  </label>
                  <label className="flex items-start gap-2">
                    <input type="radio" name="ai-night-when" className="mt-0.5 accent-accent" checked={!form.nightVision} disabled={disabled} onChange={() => set('nightVision', false)} />
                    <span>
                      {t('aiSettings.duringTheHoursBelow')}
                      <span className="block text-xs text-muted">{t('aiSettings.theSameForEveryCamera')}</span>
                    </span>
                  </label>
                </fieldset>
                <div className="flex flex-wrap items-center gap-2">
                  {t('common.from')}
                  <input type="time" aria-label={t('aiSettings.startOfTheNight')} className="h-8 rounded-md border border-line bg-bg-2 px-2" value={form.nightFrom} disabled={disabled} onChange={(e) => set('nightFrom', e.target.value)} />
                  {t('common.to')}
                  <input type="time" aria-label={t('aiSettings.endOfTheNight')} className="h-8 rounded-md border border-line bg-bg-2 px-2" value={form.nightTo} disabled={disabled} onChange={(e) => set('nightTo', e.target.value)} />
                </div>
              </div>
            )}
          </div>

          <div className="text-sm">
            <p className="mb-2 font-medium">{t('aiSettings.objectsToRecognize')}</p>
            <ObjectChoice value={form.labels} onChange={(l) => set('labels', l)} disabled={disabled} />
          </div>

          <label className="flex max-w-xl items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={form.keepPictures} disabled={disabled} onChange={(e) => set('keepPictures', e.target.checked)} />
            <span>
              {t('aiSettings.keepTheAnalysedPictures')}
              <span className="block text-xs text-muted">{t('aiSettings.everyPictureSentToThe')}</span>
            </span>
          </label>

          <label className="flex max-w-xl items-start gap-2 text-sm">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={form.zoom} disabled={disabled} onChange={(e) => set('zoom', e.target.checked)} />
            <span>
              {t('aiSettings.lookCloserAtSmallMotion')}
              <span className="block text-xs text-muted">{t('aiSettings.lookCloserAtSmallMotionHelp')}</span>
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

          {v.onnx_available && v.face_models && v.face_models.length > 0 && v.face_models.every((m) => m.downloaded) && (
            <label className="flex max-w-xl items-start gap-2 text-sm">
              <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={form.faces} disabled={disabled} onChange={(e) => set('faces', e.target.checked)} />
              <span>
                {t('aiSettings.recognizeFacesLive')}
                <span className="block text-xs text-muted">
                  {t('aiSettings.recognizeFacesLiveHelp')}{' '}
                  <Link to="/visages" className="text-accent hover:underline">{t('faces.title')}</Link>
                </span>
              </span>
            </label>
          )}

          <label className="block max-w-xl text-sm">
            {t('aiSettings.duringALongMotion')}
            <select className={`${inputCls} sm:w-72`} value={form.watch} disabled={disabled} onChange={(e) => set('watch', Number(e.target.value))}>
              {[...new Set([30, 60, 0, form.watch])].map((s) => (
                <option key={s} value={s}>
                  {s === 0 ? t('aiSettings.stopLooking') : s === 30 ? t('aiSettings.onePictureEvery30S') : s % 60 === 0 ? t('aiSettings.onePictureEverySMin', { s: s / 60 }) : t('aiSettings.onePictureEverySS', { s })}
                </option>
              ))}
            </select>
            <span className="mt-1 block text-xs text-muted">{t('aiSettings.rainWindOrHeadlightsCan')}</span>
          </label>

          <details className="text-sm">
            <summary className="cursor-pointer text-muted">{t('aiSettings.advancedSettings')}</summary>
            <div className="mt-2 grid max-w-xl gap-3 sm:grid-cols-3">
              <label>
                {t('aiSettings.picturesPerEvent')}
                <input className={inputCls} inputMode="numeric" value={form.maxPictures} disabled={disabled} onChange={(e) => set('maxPictures', e.target.value)} />
              </label>
              <label>
                {t('aiSettings.intervalS')}
                <input className={inputCls} inputMode="numeric" value={form.interval} disabled={disabled} onChange={(e) => set('interval', e.target.value)} />
              </label>
              <label>
                {t('aiSettings.timeoutS')}
                <input className={inputCls} inputMode="numeric" value={form.timeout} disabled={disabled} onChange={(e) => set('timeout', e.target.value)} />
              </label>
            </div>
            <p className="mt-1 max-w-xl text-xs text-muted">{t('aiSettings.theThumbnailIsAnalysed1')}</p>
          </details>

          <VisionPanel f={form.vision} v={v} disabled={disabled} onChange={(vision) => set('vision', vision)} />
        </>
      )}

      {error && <p className="text-sm text-err">{error}</p>}
      <SaveBar dirty={changed}>
        <Button variant="primary" icon={<Save className="size-4" />} disabledReason={viewerReason ?? problem ?? (!changed ? t('common.noChange') : busy ? t('common.applying') : null)} onClick={() => void save()}>
          {t('aiSettings.saveAndApply')}
        </Button>
        <span className="text-xs text-muted">{t('aiSettings.appliedWithoutRestartInAi')}</span>
      </SaveBar>

      {form.kind !== 'none' && <AiTest active={v.active !== null} />}
      {form.kind !== 'none' && <AiReplay active={v.active !== null} />}
    </div>
  )
}
