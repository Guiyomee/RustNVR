import { Check, Copy, Eye, EyeOff, PlugZap, RefreshCw } from 'lucide-react'
import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { describeError } from '../../api/client'
import { useReadOnly } from '../../auth/AuthGate'
import { createCamera, getDestinations, getSettings, getVideoDevices, probeCamera, probeStream, updateCamera, usbPreview } from '../../api/endpoints'
import { useAsync } from '../../hooks/useAsync'
import { useCapability, useData, useIsDemo } from '../../data/DataContext'
import { withBase } from '../../lib/build'
import { formatResolution } from '../../lib/format'
import type { Camera, CameraInput, ProbeResult, RecordMode, Transport } from '../../types/api'
import { Button } from '../ui/Button'
import { ConfirmDialog, Modal } from '../ui/Modal'
import { Segmented } from '../ui/Tabs'
import { t } from '../../lib/i18n'

interface FormState {
  name: string
  id: string
  /** Network camera (RTSP) or USB webcam. */
  source: 'rtsp' | 'usb'
  /** Webcam: device, format (empty: its default), size `WxH` (empty: its default), pictures per second, bit rate. */
  usbDevice: string
  usbFormat: string
  usbSize: string
  usbFps: string
  usbKbps: string
  url: string
  username: string
  password: string
  transport: Transport
  subUrl: string
  enabled: boolean
  record: boolean
  /** Where to record: `local` and/or destination ids. */
  destinations: string[]
  mode: RecordMode
  /** Record the sound with the video. */
  audio: boolean
  /** Per-camera retention; empty: none. */
  days: string
  gb: string
  /** Port of the ONVIF service (PTZ); empty: none. */
  onvif: string
  /** Own account of the RTSP republication; empty user: the general one. */
  rsUser: string
  rsPass: string
}

const ID_RE = /^[a-z0-9][a-z0-9_-]{0,63}$/

export function slugify(name: string): string {
  return name
    .normalize('NFD')
    .replace(/[̀-ͯ]/g, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 64)
}

function validateUrl(url: string, label: string): string | null {
  if (!url.trim()) return t('cameraForm.labelIsRequired', { label })
  let u: URL
  try {
    u = new URL(url.trim())
  } catch {
    return t('cameraForm.labelIsNotAValid', { label })
  }
  if (u.protocol !== 'rtsp:') return t('cameraForm.labelMustStartWithRtsp', { label })
  if (!u.hostname) return t('cameraForm.labelMustContainTheCamera', { label })
  if (u.username || u.password) return t('cameraForm.doNotPutCredentialsIn')
  return null
}

export function validate(f: FormState, existingIds: string[], editing: boolean, storedRestreamPassword = false, passwordRequired = false): Partial<Record<keyof FormState, string>> {
  const e: Partial<Record<keyof FormState, string>> = {}
  if (!f.name.trim()) e.name = t('cameraForm.theNameIsRequired')
  else if (f.name.length > 128) e.name = t('cameraForm.t128CharactersAtMost')
  if (!editing) {
    if (!ID_RE.test(f.id)) e.id = t('cameraForm.lowercaseLettersDigitsAnd64')
    else if (existingIds.includes(f.id)) e.id = t('cameraForm.thisIdentifierIsAlreadyUsed')
    else if (f.id === 'probe') e.id = t('cameraForm.thisIdentifierIsReserved')
  }
  const whole = (v: string, min: number, max: number) => !v.trim() || (Number.isInteger(Number(v)) && Number(v) >= min && Number(v) <= max)
  if (f.source === 'usb') {
    if (!f.usbDevice.trim().startsWith('/dev/')) e.usbDevice = t('cameraForm.chooseTheWebcamPathUnder')
    if (f.usbSize && !/^\d+x\d+$/.test(f.usbSize)) e.usbSize = t('cameraForm.sizeAs1280x720OrEmpty')
    if (!whole(f.usbFps, 1, 120)) e.usbFps = t('cameraForm.t1To120PicturesPer')
    if (!f.usbKbps.trim() || !whole(f.usbKbps, 100, 50000)) e.usbKbps = t('cameraForm.bitRateFrom100To')
  } else {
    const u = validateUrl(f.url, t('cameraForm.theMainStreamURL'))
    if (u) e.url = u
    if (f.subUrl.trim()) {
      const s = validateUrl(f.subUrl, t('cameraForm.theSubStreamURL'))
      if (s) e.subUrl = s
    }
    if (f.password && !f.username.trim()) e.username = t('cameraForm.aUsernameIsRequiredWhen')
    if (passwordRequired && !f.password) e.password = t('cameraForm.passwordNotCopied')
  }
  if (f.record && f.destinations.length === 0) e.destinations = t('cameraForm.chooseAtLeastOneRecording')
  const positive = (v: string) => !v.trim() || (Number.isInteger(Number(v)) && Number(v) > 0)
  if (!positive(f.days) || Number(f.days) > 3650) e.days = t('cameraForm.numberOfDaysBetween1')
  if (!positive(f.gb)) e.gb = t('cameraForm.wholeNumberOfGBOr')
  if (f.source === 'rtsp' && !whole(f.onvif, 1, 65535)) e.onvif = t('cameraForm.portBetween1And65535')
  if (f.rsUser.trim()) {
    if (/[:"]/.test(f.rsUser)) e.rsUser = t('cameraForm.withoutOrQuotationMark')
    if (!f.rsPass && !storedRestreamPassword) e.rsPass = t('cameraForm.aPasswordIsRequiredWith')
  }
  return e
}

/** The webcam settings of the form. */
function usbOf(f: FormState): NonNullable<CameraInput['usb']> {
  const [w, h] = f.usbSize ? f.usbSize.split('x').map(Number) : [null, null]
  return {
    device: f.usbDevice.trim(),
    input_format: f.usbFormat || null,
    width: w ?? null,
    height: h ?? null,
    framerate: f.usbFps.trim() ? Number(f.usbFps) : null,
    bitrate_kbps: Number(f.usbKbps),
  }
}

/** TOML basic strings accept JSON escapes. */
const str = (s: string) => JSON.stringify(s)

export function envVarName(id: string): string {
  return `RUSTNVR_${id.toUpperCase().replace(/[^A-Z0-9]/g, '_')}_PASSWORD`
}

export function toToml(f: FormState): string {
  const env = envVarName(f.id)
  const stream = (url: string) => {
    const parts = [`url = ${str(url.trim())}`]
    if (f.username.trim()) parts.push(`username = ${str(f.username.trim())}`)
    if (f.password) parts.push(`password_env = ${str(env)}`)
    if (f.transport !== 'tcp') parts.push(`transport = ${str(f.transport)}`)
    return `{ ${parts.join(', ')} }`
  }
  const lines = ['[[cameras]]', `id = ${str(f.id)}`, `name = ${str(f.name.trim())}`]
  if (!f.enabled) lines.push('enabled = false')
  if (f.source === 'usb') {
    const u = usbOf(f)
    const parts = [`device = ${str(u.device)}`]
    if (u.input_format) parts.push(`input_format = ${str(u.input_format)}`)
    if (u.width && u.height) parts.push(`width = ${u.width}, height = ${u.height}`)
    if (u.framerate) parts.push(`framerate = ${u.framerate}`)
    if (u.bitrate_kbps !== 2000) parts.push(`bitrate_kbps = ${u.bitrate_kbps}`)
    lines.push(`usb = { ${parts.join(', ')} }`)
  } else {
    lines.push(`main = ${stream(f.url)}`)
    if (f.subUrl.trim()) lines.push(`sub = ${stream(f.subUrl)}`)
  }
  const keep = [f.days.trim() && `, retention_days = ${f.days.trim()}`, f.gb.trim() && `, max_size_gb = ${f.gb.trim()}`, !f.audio && ", audio = false"].filter(Boolean).join('')
  lines.push(`record = { enabled = ${f.record}, mode = "${f.mode}", destinations = [${f.destinations.map(str).join(', ')}]${keep} }`)
  if (f.source === 'rtsp' && f.onvif.trim()) lines.push(`onvif = { port = ${Number(f.onvif)} }`)
  return lines.join('\n')
}

/** What a copy takes from its source besides the form (`copy_from`). */
interface CopyChoice {
  from: string
  zones: boolean
}

function toInput(f: FormState, editing: boolean, restream: boolean, copy: CopyChoice | null = null): CameraInput {
  const username = f.username.trim() || null
  // An empty field sends null: no password on creation, unchanged when editing.
  const password = f.password || null
  return {
    ...(editing ? {} : { id: f.id }),
    name: f.name.trim(),
    enabled: f.enabled,
    record: f.record,
    ...(f.source === 'usb'
      ? { main: null, sub: null, usb: usbOf(f), onvif_port: null }
      : {
          main: { url: f.url.trim(), username, password, transport: f.transport },
          sub: f.subUrl.trim() ? { url: f.subUrl.trim(), username, password, transport: f.transport } : null,
          usb: null,
          onvif_port: f.onvif.trim() ? Number(f.onvif) : null,
        }),
    record_destinations: f.destinations,
    record_mode: f.mode,
    retention_days: f.days.trim() ? Number(f.days) : null,
    max_size_gb: f.gb.trim() ? Number(f.gb) : null,
    record_audio: f.audio,
    // Not sent to a server that does not know them (it would refuse them).
    ...(restream ? { restream_username: f.rsUser.trim() || null, ...(f.rsUser.trim() && f.rsPass ? { restream_password: f.rsPass } : {}) } : {}),
    ...(copy ? { copy_from: copy.from, copy_zones: copy.zones } : {}),
  }
}

function Field({ label, error, hint, children, htmlFor }: { label: string; error?: string; hint?: ReactNode; children: ReactNode; htmlFor: string }) {
  return (
    <div className="space-y-1">
      <label htmlFor={htmlFor} className="block text-xs font-medium text-muted">
        {label}
      </label>
      {children}
      {error ? (
        <p id={`${htmlFor}-err`} className="text-xs text-err">
          {error}
        </p>
      ) : (
        hint && <p className="text-xs text-muted">{hint}</p>
      )}
    </div>
  )
}

const inputCls = (err?: string) =>
  `h-9 w-full rounded-md border bg-bg-2 px-3 text-sm outline-none focus:border-accent disabled:opacity-60 ${err ? 'border-err' : 'border-line'}`

/** New cameras do not record unless asked to. */
const empty: FormState = {
  name: '',
  id: '',
  source: 'rtsp',
  usbDevice: '',
  usbFormat: '',
  usbSize: '',
  usbFps: '',
  usbKbps: '2000',
  url: '',
  username: '',
  password: '',
  transport: 'tcp',
  subUrl: '',
  enabled: true,
  record: false,
  destinations: ['local'],
  mode: 'continuous',
  audio: true,
  days: '',
  gb: '',
  onvif: '',
  rsUser: '',
  rsPass: '',
}

function fromCamera(c: Camera): FormState {
  const usb = c.edit?.usb
  return {
    ...empty,
    name: c.name,
    id: c.id,
    enabled: c.enabled,
    record: c.recording_enabled,
    ...(usb
      ? {
          source: 'usb' as const,
          usbDevice: usb.device,
          usbFormat: usb.input_format ?? '',
          usbSize: usb.width && usb.height ? `${usb.width}x${usb.height}` : '',
          usbFps: usb.framerate?.toString() ?? '',
          usbKbps: (usb.bitrate_kbps ?? 2000).toString(),
        }
      : {}),
    url: c.edit?.main_url ?? '',
    subUrl: c.edit?.sub_url ?? '',
    username: c.edit?.username ?? '',
    transport: c.edit?.transport ?? 'tcp',
    destinations: c.record_destinations.length > 0 ? c.record_destinations : ['local'],
    mode: c.record_mode,
    audio: c.record_audio,
    days: c.retention_days?.toString() ?? '',
    gb: c.max_size_gb?.toString() ?? '',
    onvif: c.edit?.onvif_port?.toString() ?? '',
    rsUser: c.edit?.restream_username ?? '',
  }
}

/** Recording destinations to choose from, with their state. */
function DestinationChoice({ value, onChange, error }: { value: string[]; onChange: (v: string[]) => void; error?: string }) {
  const demo = useIsDemo()
  const list = useAsync((signal) => (demo ? Promise.resolve(null) : getDestinations()).then((d) => (signal.aborted ? null : d)), [demo])
  const options = list.data ?? [{ id: 'local', name: t('cameraForm.localDisk'), kind: 'local' as const, available: true, unavailable_reason: null, path: '' }]
  return (
    <fieldset className="space-y-1.5 rounded-md border border-line p-3">
      <legend className="px-1 text-xs font-medium text-muted">{t('cameraForm.recordingPlaces')}</legend>
      {options.map((d) => (
        <label key={d.id} className="flex items-start gap-2 text-sm">
          <input
            type="checkbox"
            className="mt-0.5 size-4 accent-accent"
            checked={value.includes(d.id)}
            onChange={(e) => onChange(e.target.checked ? [...value, d.id] : value.filter((x) => x !== d.id))}
          />
          <span>
            {d.name} <span className="text-xs text-muted">{d.kind === 'local' ? t('cameraForm.localDisk2') : `(${d.path})`}</span>
            {!d.available && <span className="block text-xs text-warn">{t('cameraForm.unavailable')}{d.unavailable_reason}</span>}
          </span>
        </label>
      ))}
      {error ? (
        <p className="text-xs text-err">{error}</p>
      ) : (
        <p className="text-xs text-muted">
          {t('cameraForm.eachPlaceGetsItsOwn')}
        </p>
      )}
    </fieldset>
  )
}

/** The webcam of a USB camera: chosen among the devices of the server, with what they can send. */
function UsbFields({ f, set, shown }: { f: FormState; set: <K extends keyof FormState>(k: K, v: FormState[K]) => void; shown: (k: keyof FormState) => string | undefined }) {
  const demo = useIsDemo()
  const list = useAsync(() => (demo ? Promise.resolve({ devices: [] }) : getVideoDevices()), [demo])
  const devices = (list.data?.devices ?? []).filter((d) => d.formats.length > 0 || d.error)
  const chosen = devices.find((d) => d.by_id === f.usbDevice || d.path === f.usbDevice)
  const format = chosen?.formats.find((x) => x.format === f.usbFormat)
  const sizes = (format ?? chosen?.formats[0])?.sizes.filter((s) => /^\d+x\d+$/.test(s)) ?? []
  const copy = f.usbFormat === 'h264'
  return (
    <>
      <div className="sm:col-span-2">
        <Field
          label={t('cameraForm.webcam')}
          htmlFor="cam-usb"
          error={shown('usbDevice')}
          hint={
            list.loading
              ? t('cameraForm.lookingForTheWebcamsOf')
              : list.error
                ? t('cameraForm.listUnavailableErrorTypeThe', { error: describeError(list.error) })
                : devices.length === 0
                  ? t('cameraForm.noWebcamSeenByThe')
                  : t('cameraForm.theDevV4lById')
          }
        >
          <div className="flex gap-2">
            {devices.length > 0 ? (
              <select
                id="cam-usb"
                className={inputCls(shown('usbDevice'))}
                value={f.usbDevice}
                onChange={(e) => {
                  set('usbDevice', e.target.value)
                  set('usbFormat', '')
                  set('usbSize', '')
                }}
              >
                <option value="">{t('cameraForm.choose')}</option>
                {devices.map((d) => (
                  <option key={d.path} value={d.by_id ?? d.path}>
                    {(d.name ?? d.path) + ` (${d.path})` + (d.error ? t('cameraForm.error', { error: d.error }) : '')}
                  </option>
                ))}
              </select>
            ) : (
              <input id="cam-usb" className={inputCls(shown('usbDevice'))} value={f.usbDevice} onChange={(e) => set('usbDevice', e.target.value)} placeholder="/dev/video0" autoComplete="off" spellCheck={false} />
            )}
            <Button icon={<RefreshCw className="size-4" />} disabledReason={demo ? t('common.notAvailableInDemoMode') : list.loading ? t('cameraForm.searching') : null} onClick={list.reload}>
              {t('cameraForm.reload')}
            </Button>
          </div>
        </Field>
      </div>
      <Field
        label={t('cameraForm.formatAskedToTheWebcam')}
        htmlFor="cam-usb-format"
        hint={copy ? t('cameraForm.theWebcamsH264Recorded') : t('cameraForm.mJPEGSharpPicturesUpTo')}
      >
        <select id="cam-usb-format" className={inputCls()} value={f.usbFormat} onChange={(e) => (set('usbFormat', e.target.value), set('usbSize', ''))}>
          <option value="">{t('cameraForm.theWebcamsOwnDefault')}</option>
          {(chosen?.formats ?? []).map((x) => (
            <option key={x.format} value={x.format}>
              {x.format === 'h264' ? t('cameraForm.descriptionCopiedWithoutEncoding', { description: x.description }) : x.description}
            </option>
          ))}
          {!chosen && f.usbFormat && <option value={f.usbFormat}>{f.usbFormat}</option>}
        </select>
      </Field>
      <Field label={t('cameraForm.pictureSize')} htmlFor="cam-usb-size" error={shown('usbSize')}>
        {sizes.length > 0 ? (
          <select id="cam-usb-size" className={inputCls(shown('usbSize'))} value={f.usbSize} onChange={(e) => set('usbSize', e.target.value)}>
            <option value="">{t('cameraForm.theWebcamsOwnDefault2')}</option>
            {sizes.map((s) => (
              <option key={s} value={s}>
                {s}
              </option>
            ))}
          </select>
        ) : (
          <input id="cam-usb-size" className={inputCls(shown('usbSize'))} value={f.usbSize} onChange={(e) => set('usbSize', e.target.value)} placeholder="1280x720" autoComplete="off" />
        )}
      </Field>
      <Field label={t('cameraForm.picturesPerSecond')} htmlFor="cam-usb-fps" error={shown('usbFps')} hint={t('cameraForm.emptyTheWebcams10To')}>
        <input id="cam-usb-fps" className={inputCls(shown('usbFps'))} inputMode="numeric" value={f.usbFps} onChange={(e) => set('usbFps', e.target.value)} placeholder="15" />
      </Field>
      {!copy && (
        <Field label={t('cameraForm.maximumBitRateKbitS')} htmlFor="cam-usb-kbps" error={shown('usbKbps')} hint={t('cameraForm.t2000Suit720p4000Suits')}>
          <input id="cam-usb-kbps" className={inputCls(shown('usbKbps'))} inputMode="numeric" value={f.usbKbps} onChange={(e) => set('usbKbps', e.target.value)} />
        </Field>
      )}
    </>
  )
}

type ProbeState = { kind: 'idle' } | { kind: 'running' } | { kind: 'ok'; result: ProbeResult } | { kind: 'usb'; preview: string } | { kind: 'error'; message: string }

function ProbeOutcome({ state }: { state: ProbeState }) {
  if (state.kind === 'idle') return null
  if (state.kind === 'running') return <p className="text-sm text-muted">{t('cameraForm.connectingToTheCameraUp')}</p>
  if (state.kind === 'error') return <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{t('common.failed')}{state.message}</p>
  if (state.kind === 'usb')
    return (
      <div className="rounded-md border border-line px-3 py-2 text-sm">
        <p className="text-muted">{t('cameraForm.pictureOfTheWebcamWith')}</p>
        <LivePreview src={state.preview} />
      </div>
    )
  const { result } = state
  const v = result.video
  return (
    <div className="rounded-md border border-ok/40 bg-ok/10 px-3 py-2 text-sm">
      {v ? (
        <p className="text-ok">
          {t('cameraForm.connected')}{v.codec.toUpperCase()} {formatResolution(v.width, v.height)}{t('cameraForm.firstPictureAfter')}{v.time_to_key_frame_ms}{t('cameraForm.ms')}
        </p>
      ) : (
        <p className="text-warn">{t('cameraForm.theCameraAnswersButAnnounces')}</p>
      )}
      {v && <AudioNote streams={result.streams} />}
      <p className="mt-1 text-xs text-muted">{t('cameraForm.announcedStreams')}{result.streams.map((s) => `${s.media}/${s.encoding}`).join(', ') || 'aucun'}</p>
      {result.preview && <LivePreview src={result.preview} />}
    </div>
  )
}

/** What happens to the camera's sound: AAC is recorded as is, G.711 converted to Opus. */
function AudioNote({ streams }: { streams: ProbeResult['streams'] }) {
  const audio = streams.filter((s) => s.media === 'audio')
  const kinds = audio.map((s) => s.encoding.toLowerCase())
  if (audio.length === 0) return <p className="mt-1 text-xs text-muted">{t('cameraForm.noSoundAnnouncedVideoOnly')}</p>
  if (kinds.includes('mpeg4-generic')) return <p className="mt-1 text-xs text-muted">{t('cameraForm.aACSoundRecordedWithThe')}</p>
  if (kinds.includes('pcmu') || kinds.includes('pcma')) {
    const name = kinds.includes('pcmu') ? 'G.711 µ-law (PCMU)' : 'G.711 A-law (PCMA)'
    return <p className="mt-1 text-xs text-muted">{t('cameraForm.nameSoundConvertedToOpus', { name })}</p>
  }
  const name = audio.map((s) => s.encoding.toUpperCase()).join(', ')
  return (
    <p className="mt-1 text-xs text-warn">
      {t('cameraForm.nameSoundNotRecordedRustNVR', { name })}
    </p>
  )
}

/** The camera live for a minute (motion JPEG), right after a successful test. */
function LivePreview({ src }: { src: string }) {
  const [state, setState] = useState<'loading' | 'playing' | 'ended'>('loading')
  return (
    <figure className="mt-2">
      <div className="relative aspect-video overflow-hidden rounded-md bg-black">
        <img
          src={withBase(src)}
          alt={t('cameraForm.livePreviewOfTheCamera')}
          className="size-full object-contain"
          onLoad={() => setState('playing')}
          onError={() => setState('ended')}
        />
        {state === 'loading' && <span className="absolute inset-0 grid place-items-center text-xs text-muted">{t('cameraForm.openingTheLiveView')}</span>}
      </div>
      <figcaption className="mt-1 text-xs text-muted">
        {state === 'ended'
          ? t('cameraForm.previewOverTestAgainTo')
          : t('cameraForm.livePreview4PicturesPer')}
      </figcaption>
    </figure>
  )
}

/** Values found on the network (Cameras → « Rechercher sur le réseau ») for a new camera. */
export interface CameraPreset {
  name: string
  url: string
  subUrl: string
  username: string
  password: string
  /** ONVIF port that answered, empty when unknown. */
  onvif?: string
}

/** `base`, or `base-2`, `base-3`… when taken. */
function freeId(base: string, existingIds: string[]): string {
  const id = base || 'camera'
  if (!existingIds.includes(id)) return id
  for (let n = 2; ; n++) {
    const next = `${id.slice(0, 60)}-${n}`
    if (!existingIds.includes(next)) return next
  }
}

/** The host of an `rtsp://` URL (`192.168.1.20`, `[fe80::1]`), empty if none. */
export function rtspHost(url: string): string {
  return /^rtsp:\/\/(\[[^\]]*\]|[^/:?#]*)/i.exec(url.trim())?.[1] ?? ''
}

/** `url` with its host replaced by `host` (path, port and the rest kept). */
export function withRtspHost(url: string, host: string): string {
  const m = /^(rtsp:\/\/)(\[[^\]]*\]|[^/:?#]*)/i.exec(url.trim())
  return m ? m[1] + host.trim() + url.trim().slice(m[0].length) : url
}

/** The form of a copy of `c`: its settings, a new name and identifier, no password. */
function fromCopy(c: Camera, existingIds: string[]): FormState {
  const name = t('cameraForm.copyOfName', { name: c.name })
  // The own account of the republication is not copied: its password is not either.
  return { ...fromCamera(c), name, id: freeId(slugify(name), existingIds), password: '', rsUser: '', rsPass: '' }
}

/**
 * Adds a camera (`camera` null), changes one, or adds a copy of `copyOf`:
 * the form starts from its settings, and the server copies its detection
 * settings and the viewer accounts that see it.
 */
export function CameraForm({ open, onClose, camera, existingIds, preset = null, copyOf = null }: { open: boolean; onClose: () => void; camera: Camera | null; existingIds: string[]; preset?: CameraPreset | null; copyOf?: Camera | null }) {
  const canManage = useCapability('camera_management') === true
  const usbCameras = useCapability('usb_cameras') === true
  const viewerReason = useReadOnly()
  const demo = useIsDemo()
  const { source, capabilities } = useData()
  // The server republishes over RTSP and takes a password per camera.
  const restream = capabilities?.restream_port !== undefined
  const editing = camera !== null
  // Cameras of config.toml can only be changed in that file.
  const readOnly = editing && !camera.managed
  const [f, setF] = useState<FormState>(empty)
  // The form as opened: closing asks first once something was changed.
  const [initial, setInitial] = useState<FormState>(empty)
  const [confirmDiscard, setConfirmDiscard] = useState(false)
  const [idTouched, setIdTouched] = useState(false)
  const [submitted, setSubmitted] = useState(false)
  const [showPassword, setShowPassword] = useState(false)
  const [toml, setToml] = useState<string | null>(null)
  const [copied, setCopied] = useState(false)
  const [probe, setProbe] = useState<ProbeState>({ kind: 'idle' })
  const [saving, setSaving] = useState(false)
  const [saveError, setSaveError] = useState<string | null>(null)
  // A copy: also take the zones, masks and lines of the source.
  const copying = !editing && copyOf !== null
  const [copyZones, setCopyZones] = useState(true)

  useEffect(() => {
    if (!open) return
    const start = camera ? fromCamera(camera) : copyOf ? fromCopy(copyOf, existingIds) : preset ? { ...empty, ...preset, onvif: preset.onvif ?? '', id: freeId(slugify(preset.name), existingIds) } : empty
    setF(start)
    setInitial(start)
    setConfirmDiscard(false)
    setIdTouched(editing)
    setSubmitted(false)
    setShowPassword(false)
    setToml(null)
    setCopied(false)
    setProbe({ kind: 'idle' })
    setSaving(false)
    setSaveError(null)
    setCopyZones(true)
    // existingIds is read when opening only: a new list must not reset what is typed.
  }, [open, camera, editing, preset, copyOf])

  // New camera: start from the default destination (Settings → Stockage).
  const canReadSettings = useCapability('settings_write') === true
  useEffect(() => {
    // A copy keeps the places of its source.
    if (!open || editing || copying || demo || !canReadSettings) return
    let alive = true
    Promise.all([getSettings(), getDestinations()]).then(
      ([s, list]) => {
        // A removed default falls back to the local disk, as on the server.
        const d = list.some((x) => x.id === s.default_destination) ? s.default_destination : 'local'
        const withDefault = (prev: FormState) => (prev.destinations.length === 1 && prev.destinations[0] === 'local' ? { ...prev, destinations: [d] } : prev)
        if (alive) {
          setF(withDefault)
          setInitial(withDefault)
        }
      },
      () => undefined,
    )
    return () => {
      alive = false
    }
  }, [open, editing, copying, demo, canReadSettings])

  const storedRestreamPassword = editing && camera?.edit?.restream_has_password === true
  // The password of the source is never copied: typed again when it had one.
  const passwordRequired = copying && copyOf.edit?.has_password === true
  const errors = useMemo(() => validate(f, existingIds, editing, storedRestreamPassword, passwordRequired), [f, existingIds, editing, storedRestreamPassword, passwordRequired])
  const valid = Object.keys(errors).length === 0
  const shown = (k: keyof FormState) => (submitted ? errors[k] : undefined)
  const set = <K extends keyof FormState>(k: K, v: FormState[K]) => {
    setF((prev) => {
      const next = { ...prev, [k]: v }
      if (k === 'name' && !idTouched) next.id = slugify(String(v))
      return next
    })
    setToml(null)
    setSaveError(null)
  }

  const close = () => {
    // Do not keep the password in memory once the dialog is closed.
    setF(empty)
    setInitial(empty)
    setConfirmDiscard(false)
    onClose()
  }
  const dirty = JSON.stringify(f) !== JSON.stringify(initial)
  // Escape, the cross and Annuler: what was typed is not lost by mistake.
  const requestClose = () => (dirty && !saving ? setConfirmDiscard(true) : close())

  const runProbe = async () => {
    setSubmitted(true)
    if (f.source === 'usb') {
      if (errors.usbDevice || errors.usbSize || errors.usbFps) return
      setProbe({ kind: 'running' })
      try {
        const { preview } = await usbPreview(usbOf(f))
        setProbe({ kind: 'usb', preview })
      } catch (e) {
        setProbe({ kind: 'error', message: describeError(e) })
      }
      return
    }
    if (errors.url) return
    setProbe({ kind: 'running' })
    try {
      // When editing without retyping the password, test the stored settings.
      const result =
        editing && camera?.managed && !f.password
          ? await probeCamera(camera.id)
          : await probeStream({ url: f.url.trim(), username: f.username.trim() || null, password: f.password || null, transport: f.transport })
      setProbe({ kind: 'ok', result })
    } catch (e) {
      setProbe({ kind: 'error', message: describeError(e) })
    }
  }

  const save = async () => {
    setSubmitted(true)
    if (!valid) return
    setSaving(true)
    setSaveError(null)
    try {
      const copy = copying ? { from: copyOf.id, zones: copyZones } : null
      const saved = editing ? await updateCamera(camera.id, toInput(f, true, restream)) : await createCamera(toInput(f, false, restream, copy))
      source.store.upsertCamera(saved)
      source.store.notify('info', editing ? t('cameraForm.nameChanged', { name: saved.name }) : t('cameraForm.nameAdded', { name: saved.name }), saved.id)
      close()
    } catch (e) {
      setSaveError(describeError(e))
    } finally {
      setSaving(false)
    }
  }

  const saveReason = demo
    ? t('cameraForm.demoModeNothingIsSaved')
    : viewerReason
      ? viewerReason
    : !canManage
    ? t('cameraForm.thisServerDoesNotAllow')
    : readOnly
      ? t('cameraForm.cameraDeclaredInConfigToml')
      : null

  return (
    <>
    <Modal
      open={open}
      guarded
      wide
      title={editing ? t('cameraForm.editName', { name: camera.name }) : copying ? t('cameraForm.duplicateName', { name: copyOf.name }) : t('cameraForm.addACamera')}
      onClose={requestClose}
      footer={
        <>
          <Button onClick={requestClose}>{t('common.cancel')}</Button>
          <Button
            onClick={() => {
              setSubmitted(true)
              if (valid) setToml(toToml(f))
            }}
          >
            {t('cameraForm.generateTheConfiguration')}
          </Button>
          <Button variant="primary" disabledReason={saveReason ?? (saving ? t('cameraForm.saving') : null)} onClick={() => void save()}>
            {saving ? t('common.saving') : t('common.save')}
          </Button>
        </>
      }
    >
      {readOnly && (
        <p className="mb-4 rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-xs text-warn">
          {t('cameraForm.thisCameraIsDeclaredIn')}
        </p>
      )}
      {copying && (
        <div className="mb-4 space-y-2 rounded-md border border-line bg-bg-2 px-3 py-2 text-xs text-muted">
          <p>{t('cameraForm.copyTakes', { name: copyOf.name })}</p>
          {f.source === 'rtsp' && copyOf.edit?.main_url && (
            <Field label={t('cameraForm.newAddress')} htmlFor="cam-copy-host" hint={t('cameraForm.newAddressHelp')}>
              <input
                id="cam-copy-host"
                className={inputCls()}
                value={rtspHost(f.url)}
                onChange={(e) => {
                  const host = e.target.value
                  setF((prev) => ({ ...prev, url: withRtspHost(prev.url, host), subUrl: prev.subUrl.trim() ? withRtspHost(prev.subUrl, host) : prev.subUrl }))
                  setToml(null)
                  setSaveError(null)
                }}
                placeholder="192.168.1.21"
                autoComplete="off"
                spellCheck={false}
              />
            </Field>
          )}
          <label className="flex items-start gap-2 text-sm text-fg">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={copyZones} onChange={(e) => setCopyZones(e.target.checked)} />
            <span>
              {t('cameraForm.copyZones', { name: copyOf.name })}
              <span className="block text-xs text-muted">{t('cameraForm.copyZonesHelp', { name: copyOf.name })}</span>
            </span>
          </label>
        </div>
      )}
      <form className="grid gap-4 sm:grid-cols-2" onSubmit={(e) => (e.preventDefault(), void save())} noValidate>
        <Field label={t('common.name')} htmlFor="cam-name" error={shown('name')}>
          <input id="cam-name" className={inputCls(shown('name'))} value={f.name} onChange={(e) => set('name', e.target.value)} placeholder={t('cameraForm.frontDoor')} autoComplete="off" />
        </Field>
        <Field label={t('cameraForm.technicalIdentifier')} htmlFor="cam-id" error={shown('id')} hint={t('cameraForm.usedInFolderNamesCannot')}>
          <input
            id="cam-id"
            className={inputCls(shown('id'))}
            value={f.id}
            disabled={editing}
            onChange={(e) => {
              setIdTouched(true)
              set('id', e.target.value)
            }}
            placeholder="porte-entree"
            autoComplete="off"
          />
        </Field>
        {(usbCameras || f.source === 'usb') && (
          <div className="flex flex-wrap items-center gap-3 text-sm sm:col-span-2">
            <span className="text-xs font-medium text-muted">{t('cameraForm.source')}</span>
            <Segmented
              label={t('cameraForm.cameraSource')}
              options={[
                { value: 'rtsp', label: t('cameraForm.networkCameraRTSP') },
                { value: 'usb', label: t('cameraForm.uSBWebcam') },
              ]}
              value={f.source}
              onChange={(v) => set('source', v)}
            />
          </div>
        )}
        {f.source === 'usb' ? (
          <UsbFields f={f} set={set} shown={shown} />
        ) : (
          <>
        <div className="sm:col-span-2">
          <Field
            label={t('cameraForm.rTSPURLOfTheMain')}
            htmlFor="cam-url"
            error={shown('url')}
            hint={readOnly ? t('cameraForm.theAPIDoesNotReturn') : t('cameraForm.examplesHikvisionStreamingChannels101')}
          >
            <input id="cam-url" className={inputCls(shown('url'))} value={f.url} onChange={(e) => set('url', e.target.value)} placeholder="rtsp://192.168.1.20:554/Streaming/Channels/101" autoComplete="off" spellCheck={false} />
          </Field>
        </div>
        <Field label={t('cameraForm.usernameOptional')} htmlFor="cam-user" error={shown('username')}>
          <input id="cam-user" className={inputCls(shown('username'))} value={f.username} onChange={(e) => set('username', e.target.value)} autoComplete="off" />
        </Field>
        <Field
          label={t('common.password')}
          htmlFor="cam-pass"
          error={shown('password')}
          hint={editing && camera?.edit?.has_password ? t('cameraForm.leaveEmptyToKeepThe') : copying ? t('cameraForm.passwordOfTheCopy', { name: copyOf.name }) : t('cameraForm.neverShownAgainNorReturned')}
        >
          <div className="relative">
            <input
              id="cam-pass"
              type={showPassword ? 'text' : 'password'}
              className={`${inputCls(shown('password'))} pr-10`}
              value={f.password}
              placeholder={editing && camera?.edit?.has_password ? t('cameraForm.unchanged') : ''}
              onChange={(e) => set('password', e.target.value)}
              autoComplete="new-password"
            />
            <button type="button" className="absolute top-1/2 right-2 -translate-y-1/2 text-muted hover:text-fg" aria-label={showPassword ? t('cameraForm.hideThePassword') : t('cameraForm.showThePasswordWhileTyping')} onClick={() => setShowPassword(!showPassword)}>
              {showPassword ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
            </button>
          </div>
        </Field>
        <Field label={t('cameraForm.transport')} htmlFor="cam-transport" hint={t('cameraForm.tCPIsRecommendedUDPIs')}>
          <select id="cam-transport" className={inputCls()} value={f.transport} onChange={(e) => set('transport', e.target.value as Transport)}>
            <option value="tcp">{t('cameraForm.rTSPOverTCP')}</option>
            <option value="udp">{t('cameraForm.rTPOverUDPExperimental')}</option>
          </select>
        </Field>
        <Field label={t('cameraForm.subStreamURLOptional')} htmlFor="cam-sub" error={shown('subUrl')} hint={t('cameraForm.lowResolutionUsedForThe')}>
          <input id="cam-sub" className={inputCls(shown('subUrl'))} value={f.subUrl} onChange={(e) => set('subUrl', e.target.value)} placeholder="rtsp://192.168.1.20:554/Streaming/Channels/102" autoComplete="off" spellCheck={false} />
        </Field>
        <Field
          label={t('cameraForm.oNVIFPortForMotorisedCameras')}
          htmlFor="cam-onvif"
          error={shown('onvif')}
          hint={t('cameraForm.enablesPTZControlArrowsZoom')}
        >
          <input id="cam-onvif" className={inputCls(shown('onvif'))} inputMode="numeric" value={f.onvif} onChange={(e) => set('onvif', e.target.value)} placeholder={t('cameraForm.none')} autoComplete="off" />
        </Field>
          </>
        )}
        {restream && (
          <>
            <Field
              label={t('cameraForm.rTSPRepublicationOwnUserName')}
              htmlFor="cam-rs-user"
              error={shown('rsUser')}
              hint={t('cameraForm.askedToProgramsReadingThis')}
            >
              <input id="cam-rs-user" className={inputCls(shown('rsUser'))} value={f.rsUser} onChange={(e) => set('rsUser', e.target.value)} autoComplete="off" spellCheck={false} />
            </Field>
            <Field
              label={t('cameraForm.rTSPRepublicationOwnPassword')}
              htmlFor="cam-rs-pass"
              error={shown('rsPass')}
              hint={editing && camera?.edit?.restream_has_password ? t('cameraForm.leaveEmptyToKeepThe') : t('cameraForm.neverShownAgainNorReturned')}
            >
              <input
                id="cam-rs-pass"
                type={showPassword ? 'text' : 'password'}
                className={inputCls(shown('rsPass'))}
                value={f.rsPass}
                disabled={!f.rsUser.trim()}
                placeholder={editing && camera?.edit?.restream_has_password && f.rsUser.trim() ? t('cameraForm.unchanged') : ''}
                onChange={(e) => set('rsPass', e.target.value)}
                autoComplete="new-password"
              />
            </Field>
          </>
        )}
        <div className="flex flex-col gap-2 sm:col-span-2">
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" className="size-4 accent-accent" checked={f.enabled} onChange={(e) => set('enabled', e.target.checked)} />
            {t('cameraForm.cameraOnConnectionAndLive')}
          </label>
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" className="size-4 accent-accent" checked={f.record} onChange={(e) => set('record', e.target.checked)} />
            {t('cameraForm.recordVideos')}
          </label>
          {f.record && (
            <fieldset className="ml-6 space-y-1 text-sm">
              <legend className="sr-only">{t('cameraForm.whenToRecord')}</legend>
              <label className="flex items-start gap-2">
                <input type="radio" name="cam-mode" className="mt-0.5 accent-accent" checked={f.mode === 'continuous'} onChange={() => set('mode', 'continuous')} />
                <span>{t('cameraForm.continuously')}<span className="block text-xs text-muted">{t('cameraForm.allTheTimeWithoutInterruption')}</span></span>
              </label>
              <label className="flex items-start gap-2">
                <input type="radio" name="cam-mode" className="mt-0.5 accent-accent" checked={f.mode === 'motion'} onChange={() => set('mode', 'motion')} />
                <span>
                  {t('cameraForm.onlyOnMotion')}
                  <span className="block text-xs text-muted">{t('cameraForm.aFewSecondsBeforeAnd')}</span>
                </span>
              </label>
            </fieldset>
          )}
          {f.record && f.source === 'rtsp' && (
            <label className="ml-6 flex items-start gap-2 text-sm">
              <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={f.audio} onChange={(e) => set('audio', e.target.checked)} />
              <span>
                {t('cameraForm.recordSound')}
                <span className="block text-xs text-muted">{t('cameraForm.ifTheCameraSendsSound')}</span>
              </span>
            </label>
          )}
          {f.record && <DestinationChoice value={f.destinations} onChange={(v) => set('destinations', v)} error={shown('destinations')} />}
          {f.record && (
            <div className="ml-6 grid max-w-md grid-cols-2 gap-3">
              <Field label={t('cameraForm.keepDays')} htmlFor="cam-days" error={shown('days')} hint={t('cameraForm.emptyAsSetOnThe')}>
                <input id="cam-days" className={inputCls(shown('days'))} inputMode="numeric" placeholder={t('cameraForm.unlimited')} value={f.days} onChange={(e) => set('days', e.target.value)} />
              </Field>
              <Field label={t('cameraForm.maxSizeGB')} htmlFor="cam-gb" error={shown('gb')} hint={t('cameraForm.perStorageDestination')}>
                <input id="cam-gb" className={inputCls(shown('gb'))} inputMode="numeric" placeholder={t('cameraForm.unlimited2')} value={f.gb} onChange={(e) => set('gb', e.target.value)} />
              </Field>
            </div>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-3 sm:col-span-2">
          <Button
            icon={<PlugZap className="size-4" />}
            onClick={() => void runProbe()}
            disabledReason={
              demo
                ? t('common.notAvailableInDemoMode')
                : probe.kind === 'running'
                  ? t('cameraForm.testing')
                  : null
            }
          >
            {f.source === 'usb' ? t('cameraForm.showThePicture') : t('cameraForm.testTheConnection')}
          </Button>
          <span className="text-xs text-muted">
            {f.source === 'usb'
              ? t('cameraForm.opensTheWebcamWithThese')
              : t('cameraForm.checksTheURLTheCredentials')}
          </span>
        </div>
        <div className="sm:col-span-2">
          <ProbeOutcome state={probe} />
        </div>
        <button type="submit" className="hidden" />
      </form>

      {saveError && <p className="mt-4 rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{t('cameraForm.cannotSave')}{saveError}</p>}

      {toml && (
        <div className="mt-5 space-y-2">
          <div className="flex items-center justify-between">
            <p className="text-sm font-medium">{t('cameraForm.blockForConfigToml')}</p>
            <Button
              size="sm"
              icon={copied ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
              onClick={() => void navigator.clipboard?.writeText(toml).then(() => setCopied(true))}
              disabledReason={navigator.clipboard ? null : t('cameraForm.clipboardUnavailableInsecureContextSelect')}
            >
              {copied ? t('cameraForm.copied') : t('cameraForm.copy')}
            </Button>
          </div>
          <pre className="overflow-x-auto rounded-md border border-line bg-bg-2 p-3 text-xs">{toml}</pre>
          {f.password && (
            <p className="text-xs text-muted">
              {t('cameraForm.setThePasswordInThe')}<code className="text-fg">{envVarName(f.id)}</code>{t('cameraForm.itDoesNotAppearAbove')}
            </p>
          )}
        </div>
      )}
    </Modal>
    <ConfirmDialog
      open={open && confirmDiscard}
      title={t('cameraForm.discardTheChanges')}
      message={t('cameraForm.theSettingsOfThisCamera')}
      confirmLabel={t('cameraForm.discard')}
      danger
      onConfirm={close}
      onCancel={() => setConfirmDiscard(false)}
    />
    </>
  )
}
