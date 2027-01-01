import { Plus, Save, Send, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { getWebhooks, setWebhooks, testWebhook } from '../../api/endpoints'
import { useAuth, useReadOnly } from '../../auth/AuthGate'
import { useIsDemo, useLive } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { OBJECT_GROUPS, objectLabel } from '../../lib/objects'
import type { Webhook, WebhookEvent, WebhookKind, WebhookMessage } from '../../types/api'
import { Button } from '../ui/Button'
import { ErrorState, LoadingState } from '../ui/States'
import { ScheduleEditor } from '../ui/ScheduleEditor'
import { Switch } from '../ui/Switch'
import { t } from '../../lib/i18n'
import { SaveBar } from '../ui/Unsaved'

const inputCls = 'mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent disabled:opacity-60'

const EVENTS: { key: Webhook['events'][number]; label: string; help: string }[] = [
  { key: 'motion', label: t('common.motion'), help: t('webhooksSettings.withThePicture1S') },
  { key: 'objects', label: t('common.recognizedObjects'), help: t('webhooksSettings.optionalAIPictureWithBoxes') },
  { key: 'end', label: t('webhooksSettings.endOfTheEvent'), help: t('webhooksSettings.lengthAndObjectsNoPicture') },
  { key: 'crossing', label: t('webhooksSettings.lineCrossing'), help: t('webhooksSettings.crossingLineCrossedWithThe') },
  { key: 'storage', label: t('webhooksSettings.storageDegraded'), help: t('webhooksSettings.shareNotMountedReadOnly') },
  { key: 'backup', label: t('webhooksSettings.backupAlert'), help: t('webhooksSettings.backupAlertHelp') },
  { key: 'camera', label: t('webhooksSettings.cameraOfflineBack'), help: t('webhooksSettings.noPictureFor1Min') },
  { key: 'recording', label: t('webhooksSettings.recordingError'), help: t('webhooksSettings.cannotWriteDiskFullDisk') },
  { key: 'ai', label: t('webhooksSettings.aIFailingBack'), help: t('webhooksSettings.objectRecognitionFailed3Times') },
  { key: 'clip', label: t('webhooksSettings.clipReady'), help: t('webhooksSettings.addressOfTheClipOf') },
  { key: 'timelapse', label: t('webhooksSettings.timeLapseReady'), help: t('webhooksSettings.addressOfTheVideoOf') },
  { key: 'description', label: t('webhooksSettings.visionDescription'), help: t('webhooksSettings.visionDescriptionHelp') },
  { key: 'face', label: t('webhooksSettings.faceRecognized'), help: t('webhooksSettings.faceRecognizedHelp') },
]

/** Calls sent to JSON webhooks only (an address to fetch; Discord, ntfy, Telegram send their own clip). */
type JsonOnly = 'clip' | 'timelapse'
/** Kinds of message that can be written: the calls, and the video. */
type MessageKind = Exclude<WebhookEvent, 'timelapse'>
/** Kinds of call of a message webhook. */
const MESSAGE_EVENTS = EVENTS.filter((e): e is (typeof EVENTS)[number] & { key: Exclude<WebhookEvent, JsonOnly> } => e.key !== 'clip' && e.key !== 'timelapse')

/** Objects offered as filters: the usual ones (people, vehicles, animals). */
const FILTER_OBJECTS = OBJECT_GROUPS.flatMap((g) => g.labels).slice(0, 24)
/** Those of what cameras detect themselves (ONVIF, « Personne » is in the list above). */
const CAMERA_OBJECTS = ['vehicle', 'animal', 'face', 'visitor', 'package']

const blank = (): Webhook => ({ name: '', url: '', kind: 'json', enabled: true, cameras: [], objects: [], events: ['motion', 'objects'], image: true })

/** Same rule as `WebhookConfig::is_discord` on the server. */
function isDiscord(url: string): boolean {
  return /^https?:\/\/(?:[^/@]*@)?(?:(?:ptb|canary)\.)?discord(?:app)?\.com(?::\d+)?\/api\/webhooks\//i.test(url.trim())
}

/** The kind of a webhook (as the server: a Discord address without kind is Discord). */
function kindOf(h: Webhook): WebhookKind {
  return h.kind ?? (isDiscord(h.url) ? 'discord' : 'json')
}

const KINDS: { key: WebhookKind; label: string; help: string }[] = [
  { key: 'json', label: t('webhooksSettings.webhookJSON'), help: t('webhooksSettings.n8nNodeREDHomeAssistant') },
  { key: 'discord', label: 'Discord', help: t('webhooksSettings.aMessageInAChannel') },
  { key: 'ntfy', label: 'ntfy', help: t('webhooksSettings.aNotificationOnThePhone') },
  { key: 'telegram', label: 'Telegram', help: t('webhooksSettings.aMessageFromABot') },
]

/** Longest custom title or text, and longest wait (same limits as the server). */
const TEMPLATE_CHARS = 500
const COOLDOWN_MAX = 1440

/** Default title and text of each kind of call (shown as examples), and its variables. */
const MESSAGE_HELP: Record<MessageKind, { title: string; text: string; vars: string[] }> = {
  motion: { title: t('webhooksSettings.exampleMotionTitle'), text: t('webhooksSettings.exampleMotionText'), vars: ['camera', 'objet', 'zones', 'heure', 'date'] },
  objects: { title: '{objet} · {camera}', text: t('webhooksSettings.exampleObjectsText'), vars: ['camera', 'objet', 'objets', 'plaque', 'zones', 'heure', 'date'] },
  end: { title: t('webhooksSettings.exampleEndTitle'), text: t('webhooksSettings.exampleEndText'), vars: ['camera', 'objet', 'objets', 'plaque', 'zones', 'duree', 'heure', 'date'] },
  crossing: { title: '{objet} · {ligne} · {camera}', text: t('webhooksSettings.exampleCrossingText'), vars: ['camera', 'ligne', 'sens', 'compte', 'objet', 'heure', 'date'] },
  storage: { title: t('webhooksSettings.exampleStorageTitle'), text: '{erreur}', vars: ['stockage', 'etat', 'erreur', 'heure', 'date'] },
  backup: { title: t('webhooksSettings.exampleBackupTitle'), text: '{erreur}', vars: ['sauvegarde', 'etat', 'erreur', 'heure', 'date'] },
  camera: { title: t('webhooksSettings.exampleCameraTitle'), text: t('webhooksSettings.exampleCameraText'), vars: ['camera', 'etat', 'erreur', 'duree', 'heure', 'date'] },
  recording: { title: t('webhooksSettings.exampleRecordingTitle'), text: '{erreur}', vars: ['camera', 'etat', 'erreur', 'echecs', 'duree', 'heure', 'date'] },
  ai: { title: t('webhooksSettings.exampleAiTitle'), text: '{erreur}', vars: ['etat', 'erreur', 'echecs', 'duree', 'heure', 'date'] },
  description: { title: t('webhooksSettings.exampleDescriptionTitle'), text: '{description}\n{objets}', vars: ['camera', 'description', 'objet', 'objets', 'zones', 'heure', 'date'] },
  clip: { title: '🎬 {objet} · {camera}', text: t('webhooksSettings.exampleClipText'), vars: ['camera', 'objet', 'objets', 'plaque', 'zones', 'description', 'duree', 'heure', 'date'] },
  face: { title: '👤 {personne} · {camera}', text: t('webhooksSettings.exampleFaceText'), vars: ['camera', 'personne', 'score', 'heure', 'date'] },
}

/** Whether the message of `key` is used by `h`: its call is ticked, or its video. */
const messageUsed = (h: Webhook, key: WebhookEvent) => (key === 'clip' ? Boolean(h.clip) : h.events.includes(key))

const PRIORITIES: { value: string; label: string }[] = [
  { value: '', label: t('common.default') },
  { value: '1', label: t('webhooksSettings.t1MinNoNotification') },
  { value: '2', label: t('webhooksSettings.t2Low') },
  { value: '3', label: t('webhooksSettings.t3Normal') },
  { value: '4', label: t('webhooksSettings.t4High') },
  { value: '5', label: t('webhooksSettings.t5Urgent') },
]

/** The messages worth saving: blank fields and empty messages left out. */
function cleanMessages(h: Webhook): Webhook['messages'] {
  const out: Partial<Record<WebhookEvent, WebhookMessage>> = {}
  for (const [key, m] of Object.entries(h.messages ?? {}) as [WebhookEvent, WebhookMessage | undefined][]) {
    if (!m || !messageUsed(h, key)) continue
    const title = (m.title ?? '').trim()
    const text = (m.text ?? '').trim()
    const kept: WebhookMessage = {}
    if (title) kept.title = title
    if (text) kept.text = text
    if (m.priority) kept.priority = m.priority
    if (m.silent) kept.silent = true
    if (Object.keys(kept).length > 0) out[key] = kept
  }
  return out
}

/** Why `h` cannot be saved or tried yet (same checks as the server), or null. */
function hookProblem(h: Webhook): string | null {
  const wait = h.cooldown_minutes ?? 0
  if (!Number.isInteger(wait) || wait < 0 || wait > COOLDOWN_MAX) return t('webhooksSettings.waitBetweenTwoNotifications0', { COOLDOWN_MAX })
  const long = Object.values(h.messages ?? {}).some((m) => (m?.title ?? '').length > TEMPLATE_CHARS || (m?.text ?? '').length > TEMPLATE_CHARS)
  if (long) return t('webhooksSettings.tEMPLATECHARSCharactersAtMost', { TEMPLATE_CHARS })
  const kind = kindOf(h)
  if (kind === 'telegram') {
    if (!/^\d+:[A-Za-z0-9_-]{20,}$/.test((h.token ?? '').trim())) return t('webhooksSettings.botTokenExpected123456789AA')
    if (!/^(-?\d+|@[A-Za-z0-9_]{4,})$/.test((h.chat_id ?? '').trim())) return t('webhooksSettings.chatIdentifierExpectedANumber')
    return null
  }
  if (!/^https?:\/\/.{3,}/.test(h.url.trim())) return t('webhooksSettings.httpOrHttpsAddressExpected')
  if (kind === 'discord' && !isDiscord(h.url)) return t('webhooksSettings.discordWebhookAddressExpectedHttps')
  return null
}

/** Title, text and delivery chosen for the kinds of call of a message webhook. */
function MessagesEditor({ hook, kind, onChange, disabled }: { hook: Webhook; kind: WebhookKind; onChange: (h: Webhook) => void; disabled: boolean }) {
  const kinds: { key: MessageKind; label: string }[] = [...MESSAGE_EVENTS, { key: 'clip', label: t('webhooksSettings.videoOfTheEvent') }]
  const chosen = kinds.filter((e) => messageUsed(hook, e.key))
  const setMessage = (key: WebhookEvent, change: Partial<WebhookMessage>) =>
    onChange({ ...hook, messages: { ...(hook.messages ?? {}), [key]: { ...(hook.messages?.[key] ?? {}), ...change } } })
  const custom = chosen.filter((e) => {
    const m = hook.messages?.[e.key]
    return Boolean(m && ((m.title ?? '').trim() || (m.text ?? '').trim() || m.priority || m.silent))
  }).length
  return (
    <details className="rounded-md border border-line px-3 py-2 text-sm" open={custom > 0 ? true : undefined}>
      <summary className="cursor-pointer text-xs text-muted">
        {t('webhooksSettings.customizeTheMessages')}
        {custom > 0 && (custom > 1 ? t('webhooksSettings.customCustomized', { custom }) : t('webhooksSettings.customCustomized2', { custom }))}
      </summary>
      <p className="mt-2 text-xs text-muted">
        {t(
          'webhooksSettings.leftBlankTheTitleAnd',
        )}
      </p>
      {chosen.length === 0 && <p className="mt-2 text-xs text-muted">{t('webhooksSettings.tickTheKindsOfCall')}</p>}
      <div className="mt-2 space-y-3">
        {chosen.map((e) => {
          const m = hook.messages?.[e.key] ?? {}
          const help = MESSAGE_HELP[e.key]
          return (
            <fieldset key={e.key} className="space-y-2 rounded-md border border-line p-3">
              <legend className="px-1 text-xs font-medium">{e.label}</legend>
              <label className="block text-xs text-muted">
                {t('webhooksSettings.title')}
                <input className={inputCls} value={m.title ?? ''} disabled={disabled} placeholder={help.title} maxLength={TEMPLATE_CHARS} onChange={(ev) => setMessage(e.key, { title: ev.target.value })} />
              </label>
              <label className="block text-xs text-muted">
                {t('webhooksSettings.text')}
                <textarea className={`${inputCls} h-16 py-1.5`} value={m.text ?? ''} disabled={disabled} placeholder={help.text} maxLength={TEMPLATE_CHARS} onChange={(ev) => setMessage(e.key, { text: ev.target.value })} />
              </label>
              <div className="flex flex-wrap items-end gap-4">
                {kind === 'ntfy' && (
                  <label className="max-w-full w-56 text-xs text-muted">
                    {t('webhooksSettings.ntfyPriority')}
                    <select className={inputCls} value={m.priority ? String(m.priority) : ''} disabled={disabled} onChange={(ev) => setMessage(e.key, { priority: ev.target.value ? Number(ev.target.value) : null })}>
                      {PRIORITIES.map((p) => (
                        <option key={p.value} value={p.value}>
                          {p.label}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                {kind === 'telegram' && (
                  <label className="flex items-center gap-2 text-xs">
                    <input type="checkbox" className="size-4 accent-accent" disabled={disabled} checked={Boolean(m.silent)} onChange={(ev) => setMessage(e.key, { silent: ev.target.checked })} />
                    {t('webhooksSettings.withoutSound')}
                  </label>
                )}
                <span className="text-xs text-muted">
                  {t('webhooksSettings.variables')}
                  {help.vars.map((v) => (
                    <code key={v} className="mr-1">{`{${v}}`}</code>
                  ))}
                </span>
              </div>
            </fieldset>
          )
        })}
      </div>
    </details>
  )
}

function toggle<T>(list: T[], v: T): T[] {
  return list.includes(v) ? list.filter((x) => x !== v) : [...list, v]
}

function Chip({ on, label, onClick, disabled }: { on: boolean; label: string; onClick: () => void; disabled: boolean }) {
  return (
    <button
      type="button"
      aria-pressed={on}
      disabled={disabled}
      onClick={onClick}
      className={`rounded-full border px-2.5 py-0.5 text-xs transition-colors disabled:opacity-50 ${on ? 'border-accent bg-accent/15 text-fg' : 'border-line text-muted hover:text-fg'}`}
    >
      {label}
    </button>
  )
}

/** One webhook being edited. */
function HookEditor({ hook, onChange, onRemove, disabled }: { hook: Webhook; onChange: (h: Webhook) => void; onRemove: () => void; disabled: boolean }) {
  const cameras = useLive((s) => s.cameras)
  const [trying, setTrying] = useState(false)
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null)
  const set = <K extends keyof Webhook>(k: K, v: Webhook[K]) => onChange({ ...hook, [k]: v })
  const tryIt = async () => {
    setTrying(true)
    setResult(null)
    try {
      const r = await testWebhook(hook)
      setResult(r.error ? { ok: false, text: t('webhooksSettings.failedErrorMsMs', { error: r.error, ms: r.ms }) } : { ok: true, text: t('webhooksSettings.answerStatusInMsMs', { status: r.status, ms: r.ms }) })
    } catch (e) {
      setResult({ ok: false, text: describeError(e) })
    } finally {
      setTrying(false)
    }
  }
  const kind = kindOf(hook)
  const problem = hookProblem(hook)
  const info = KINDS.find((k) => k.key === kind)
  return (
    <div className="space-y-3 rounded-md border border-line p-4">
      <div className="flex flex-wrap items-end gap-3">
        <label className="w-44 text-sm">
          {t('common.type')}
          <select className={inputCls} value={kind} disabled={disabled} onChange={(e) => onChange({ ...hook, kind: e.target.value as WebhookKind })}>
            {KINDS.map((k) => (
              <option key={k.key} value={k.key}>
                {k.label}
              </option>
            ))}
          </select>
        </label>
        <label className="w-48 text-sm">
          {t('common.name')}
          <input className={inputCls} value={hook.name} disabled={disabled} placeholder={kind === 'json' ? 'n8n' : info?.label} onChange={(e) => set('name', e.target.value)} />
        </label>
        <Switch checked={hook.enabled} onChange={(v) => set('enabled', v)} label={t('webhooksSettings.active')} disabledReason={disabled ? t('common.readOnly') : null} />
      </div>
      {info && <p className="text-xs text-muted">{info.help}</p>}
      <div className="flex flex-wrap items-end gap-3">
        {kind === 'telegram' ? (
          <>
            <label className="min-w-[min(18rem,100%)] flex-1 text-sm">
              {t('webhooksSettings.botToken')}
              <input className={inputCls} type="password" autoComplete="off" value={hook.token ?? ''} disabled={disabled} placeholder="123456789:AAH…" onChange={(e) => set('token', e.target.value)} />
            </label>
            <label className="max-w-full w-56 text-sm">
              {t('webhooksSettings.chatIdentifier')}
              <input className={inputCls} value={hook.chat_id ?? ''} disabled={disabled} placeholder="123456789" onChange={(e) => set('chat_id', e.target.value)} />
            </label>
          </>
        ) : (
          <label className="min-w-[min(18rem,100%)] flex-1 text-sm">
            {kind === 'ntfy' ? t('webhooksSettings.topicAddress') : kind === 'discord' ? t('webhooksSettings.discordWebhookAddress') : t('webhooksSettings.addressCalledPOST')}
            <input
              className={inputCls}
              value={hook.url}
              disabled={disabled}
              placeholder={kind === 'ntfy' ? 'https://ntfy.sh/maison-a7k2p9' : kind === 'discord' ? 'https://discord.com/api/webhooks/…' : 'https://n8n.maison/webhook/…'}
              onChange={(e) => set('url', e.target.value)}
            />
            {kind === 'ntfy' && <span className="mt-1 block text-xs text-muted">{t('webhooksSettings.onNtfyShTheTopic')}</span>}
          </label>
        )}
        {kind === 'ntfy' && (
          <label className="max-w-full w-64 text-sm">
            {t('webhooksSettings.accessTokenOptional')}
            <input className={inputCls} type="password" autoComplete="off" value={hook.token ?? ''} disabled={disabled} placeholder="tk_…" onChange={(e) => set('token', e.target.value || null)} />
          </label>
        )}
      </div>
      <div className="space-y-1 text-sm">
        <span className="text-xs text-muted">{t('webhooksSettings.calledFor')}</span>
        <div className="flex flex-wrap gap-4">
          {(kind === 'json' ? EVENTS : MESSAGE_EVENTS).map((e) => (
            <label key={e.key} className="flex items-start gap-2">
              <input type="checkbox" className="mt-0.5 size-4 accent-accent" disabled={disabled} checked={hook.events.includes(e.key)} onChange={() => set('events', toggle(hook.events, e.key))} />
              <span>
                {e.label}
                <span className="block text-xs text-muted">{e.help}</span>
              </span>
            </label>
          ))}
          <label className="flex items-start gap-2">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" disabled={disabled} checked={hook.image} onChange={(e) => set('image', e.target.checked)} />
            <span>
              {t('webhooksSettings.attachThePicture')}
              <span className="block text-xs text-muted">{kind === 'json' ? t('webhooksSettings.jPEGInBase64InsideThe') : t('webhooksSettings.jPEGAttachedToTheMessage')}</span>
            </span>
          </label>
          <label className="flex items-start gap-2">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" disabled={disabled} checked={hook.journeys ?? false} onChange={(e) => set('journeys', e.target.checked)} />
            <span>
              {t('webhooksSettings.groupTheJourneys')}
              <span className="block text-xs text-muted">
                {t('webhooksSettings.journeysBetweenCamerasSettingsJourneys')}
              </span>
            </span>
          </label>
          {kind !== 'json' && (
            <label className="flex items-start gap-2">
              <input type="checkbox" className="mt-0.5 size-4 accent-accent" disabled={disabled} checked={hook.clip ?? false} onChange={(e) => set('clip', e.target.checked)} />
              <span>
                {t('webhooksSettings.alsoSendAShortVideo')}
                <span className="block text-xs text-muted">{t('webhooksSettings.t7To15SFrom')}</span>
              </span>
            </label>
          )}
          {kind !== 'json' && (
            <label className={`flex items-start gap-2 ${hook.clip ? '' : 'opacity-60'}`} title={hook.clip ? undefined : t('webhooksSettings.videoOnlyNeedsTheVideo')}>
              <input type="checkbox" className="mt-0.5 size-4 accent-accent" disabled={disabled || !hook.clip} checked={Boolean(hook.clip && hook.clip_only)} onChange={(e) => set('clip_only', e.target.checked)} />
              <span>
                {t('webhooksSettings.videoOnly')}
                <span className="block text-xs text-muted">{t('webhooksSettings.videoOnlyHelp')}</span>
              </span>
            </label>
          )}
        </div>
      </div>
      <label className="flex flex-wrap items-center gap-2 text-sm">
        {t('webhooksSettings.atMostOneNotificationEvery')}
        <input
          type="number"
          min={0}
          max={COOLDOWN_MAX}
          className="h-8 w-20 rounded-md border border-line bg-bg-2 px-2 text-sm text-fg outline-none focus:border-accent disabled:opacity-60"
          value={hook.cooldown_minutes ?? 0}
          disabled={disabled}
          onChange={(e) => set('cooldown_minutes', e.target.value === '' ? 0 : Number(e.target.value))}
        />
        {t('webhooksSettings.minPerCamera')}
        <span className="block w-full text-xs text-muted">
          {t(
            'webhooksSettings.t0NoLimitTheFirst',
          )}
        </span>
      </label>
      <div className="space-y-1">
        <p className="text-sm">{t('webhooksSettings.schedule')}</p>
        <p className="text-xs text-muted">
          {t(
            'webhooksSettings.daysAndHoursWhenDetections',
          )}
        </p>
        <ScheduleEditor value={hook.schedule ?? []} onChange={(schedule) => set('schedule', schedule)} disabled={disabled} what={t('webhooksSettings.detectionsAreSent')} />
      </div>
      {kind !== 'json' && <MessagesEditor hook={hook} kind={kind} onChange={onChange} disabled={disabled} />}
      <div className="space-y-1">
        <span className="text-xs text-muted">{t('webhooksSettings.camerasNoneTickedAll')}</span>
        <div className="flex flex-wrap gap-1.5">
          {cameras.map((c) => (
            <Chip key={c.id} on={hook.cameras.includes(c.id)} label={c.name} disabled={disabled} onClick={() => set('cameras', toggle(hook.cameras, c.id))} />
          ))}
        </div>
      </div>
      <div className="space-y-1">
        <span className="text-xs text-muted">{t('webhooksSettings.objectsNoneTickedEveryEvent')}</span>
        <div className="flex flex-wrap gap-1.5">
          {FILTER_OBJECTS.map((l) => (
            <Chip key={l} on={hook.objects.includes(l)} label={objectLabel(l)} disabled={disabled} onClick={() => set('objects', toggle(hook.objects, l))} />
          ))}
        </div>
        <span className="block pt-1 text-xs text-muted">{t('webhooksSettings.detectedByTheCameraItself')}</span>
        <div className="flex flex-wrap gap-1.5">
          {CAMERA_OBJECTS.map((l) => (
            <Chip key={l} on={hook.objects.includes(l)} label={objectLabel(l)} disabled={disabled} onClick={() => set('objects', toggle(hook.objects, l))} />
          ))}
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" icon={<Send className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : problem ?? (trying ? t('webhooksSettings.calling') : null)} onClick={() => void tryIt()}>
          {t('webhooksSettings.try')}
        </Button>
        <Button size="sm" icon={<Trash2 className="size-3.5" />} disabledReason={disabled ? t('common.readOnly') : null} onClick={onRemove}>
          {t('common.delete')}
        </Button>
        {result && <span className={`text-xs ${result.ok ? 'text-ok' : 'text-err'}`}>{result.text}</span>}
      </div>
    </div>
  )
}

/** Paramètres → Webhooks. */
export function WebhooksSettings() {
  const demo = useIsDemo()
  const { user } = useAuth()
  const readOnly = useReadOnly()
  const admin = !user || user.role === 'admin'
  const loaded = useAsync(() => (demo || !admin ? Promise.resolve(null) : getWebhooks()), [demo, admin])
  const [hooks, setHooks] = useState<Webhook[] | null>(null)
  const [saved, setSaved] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [done, setDone] = useState(false)
  useEffect(() => {
    if (loaded.data) {
      setHooks(loaded.data)
      setSaved(JSON.stringify(loaded.data))
    }
  }, [loaded.data])

  if (demo) return <p className="px-5 py-4 text-sm text-muted">{t('common.notAvailableInDemoMode')}</p>
  if (!admin) return <p className="px-5 py-4 text-sm text-muted">{t('webhooksSettings.webhooksAreForAdministratorsOnly')}</p>
  if (loaded.error && !hooks) return <ErrorState compact error={loaded.error} onRetry={loaded.reload} />
  if (!hooks) return <LoadingState compact />

  const disabled = readOnly !== null || busy
  const changed = JSON.stringify(hooks) !== saved
  const problem = hooks.some((h) => !h.name.trim()) ? t('webhooksSettings.eachWebhookNeedsAName') : (hooks.map(hookProblem).find((p) => p !== null) ?? (hooks.some((h) => h.events.length === 0) ? t('webhooksSettings.tickAtLeastOneKind') : null))
  const save = async () => {
    setBusy(true)
    setError(null)
    setDone(false)
    try {
      // Only the fields of its kind are kept (a token typed for another kind is not sent).
      const next = await setWebhooks(
        hooks.map((h) => {
          const kind = kindOf(h)
          const token = (h.token ?? '').trim()
          return {
            ...h,
            kind,
            name: h.name.trim(),
            url: kind === 'telegram' ? '' : h.url.trim(),
            token: (kind === 'ntfy' || kind === 'telegram') && token ? token : null,
            chat_id: kind === 'telegram' ? (h.chat_id ?? '').trim() : null,
            // RustNVR's JSON is never changed: no message for it.
            messages: kind === 'json' ? {} : cleanMessages(h),
            cooldown_minutes: h.cooldown_minutes ?? 0,
            schedule: h.schedule ?? [],
            clip: kind !== 'json' && (h.clip ?? false),
            clip_only: kind !== 'json' && Boolean(h.clip && h.clip_only),
            journeys: h.journeys ?? false,
          }
        }),
      )
      setHooks(next)
      setSaved(JSON.stringify(next))
      setDone(true)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-4 px-5 py-4">
      {hooks.length === 0 && <p className="text-sm text-muted">{t('webhooksSettings.noWebhookAddOneAn')}</p>}
      {hooks.map((h, i) => (
        <HookEditor key={i} hook={h} disabled={disabled} onChange={(next) => setHooks(hooks.map((x, j) => (j === i ? next : x)))} onRemove={() => setHooks(hooks.filter((_, j) => j !== i))} />
      ))}
      <SaveBar dirty={changed}>
        <Button icon={<Plus className="size-4" />} disabledReason={disabled ? t('common.readOnly') : hooks.length >= 20 ? t('webhooksSettings.t20WebhooksAtMost') : null} onClick={() => setHooks([...hooks, blank()])}>
          {t('webhooksSettings.addAWebhook')}
        </Button>
        <Button variant="primary" icon={<Save className="size-4" />} disabledReason={readOnly ?? (busy ? t('common.saving') : !changed ? t('webhooksSettings.noChange') : problem)} onClick={() => void save()}>
          {t('common.save')}
        </Button>
        {done && !changed && <span className="text-xs text-ok">{t('webhooksSettings.savedAppliedAtOnce')}</span>}
        {error && <span className="text-sm text-err">{error}</span>}
      </SaveBar>
      <details className="text-xs text-muted">
        <summary className="cursor-pointer">{t('webhooksSettings.contentSent')}</summary>
        <pre className="mt-2 overflow-auto rounded bg-bg-2 p-3 font-mono whitespace-pre-wrap">{`POST <adresse>  (Content-Type: application/json)
{ "type": "motion" | "objects" | "end" | "test",
  "camera": "jardin", "camera_name": "Jardin",
  "event": { "id": 42, "start_ms": …, "end_ms": null, "score": 0.31,
             "zones": ["Allée"], "objects": [{ "label": "person", "score": 0.87, "bbox": [x1, y1, x2, y2], "zone": "Allée" }] },
  "image": "data:image/jpeg;base64,…" | null,
  "rustnvr": "2026.11.1" }`}</pre>
        <p className="mt-2">{t('webhooksSettings.discordNtfyAndTelegramGet')}</p>
        {t('webhooksSettings.aCallWithoutAnswerWithin')}
      </details>
    </div>
  )
}
