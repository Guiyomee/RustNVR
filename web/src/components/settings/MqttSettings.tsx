import { Save } from 'lucide-react'
import { useState } from 'react'
import { describeError } from '../../api/client'
import { useReadOnly } from '../../auth/AuthGate'
import { getMqtt, setMqtt } from '../../api/endpoints'
import { useCapability, useIsDemo } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import type { EventClips, MqttInput, MqttView } from '../../types/api'
import { Button } from '../ui/Button'
import { Badge } from '../ui/Card'
import { ErrorState, LoadingState } from '../ui/States'
import { t } from '../../lib/i18n'
import { SaveBar } from '../ui/Unsaved'

const inputCls = 'mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent disabled:opacity-60'

interface Form {
  enabled: boolean
  host: string
  port: string
  tls: boolean
  caFile: string
  username: string
  /** Empty: keep the stored password. */
  password: string
  clearPassword: boolean
  client_id: string
  topic_prefix: string
  discovery: boolean
  discovery_prefix: string
  clips: boolean
  clipBefore: string
  clipAfter: string
  clipMax: string
  clipHeight: number
  clipMb: string
  clipDays: string
  clipBase: string
}

const CLIP_HEIGHTS = [0, 360, 480, 720, 1080]

function toForm(v: MqttView): Form {
  return {
    enabled: v.enabled,
    host: v.host,
    port: String(v.port),
    tls: v.tls,
    caFile: v.ca_file ?? '',
    username: v.username ?? '',
    password: '',
    clearPassword: false,
    client_id: v.client_id,
    topic_prefix: v.topic_prefix,
    discovery: v.discovery,
    discovery_prefix: v.discovery_prefix,
    clips: v.clips.enabled,
    clipBefore: String(v.clips.before_s),
    clipAfter: String(v.clips.after_s),
    clipMax: String(v.clips.max_s),
    clipHeight: v.clips.height,
    clipMb: String(v.clips.max_mb),
    clipDays: String(v.clips.retention_days),
    clipBase: v.clips.base_url ?? '',
  }
}

/** A whole number from `min` to `max`, else null. */
function within(s: string, min: number, max: number): number | null {
  const n = Number(s)
  return Number.isInteger(n) && n >= min && n <= max ? n : null
}

/** The clip settings of the form (null fields when invalid). */
function clipsOf(f: Form) {
  return {
    enabled: f.clips,
    before_s: within(f.clipBefore, 0, 30),
    after_s: within(f.clipAfter, 0, 60),
    max_s: within(f.clipMax, 5, 300),
    height: f.clipHeight,
    max_mb: within(f.clipMb, 1, 500),
    retention_days: within(f.clipDays, 1, 90),
    base_url: f.clipBase.trim() || null,
  }
}

const baseOk = (u: string) => !u || (/^https?:\/\/[^/\s?#@"'][^\s?#@"']*$/.test(u) && u.length <= 200)

const topicOk = (t: string) => t.length > 0 && !t.startsWith('/') && !t.endsWith('/') && !/[#+]/.test(t)

function Status({ v }: { v: MqttView }) {
  if (!v.enabled) return <Badge>{t('mqttSettings.off')}</Badge>
  if (v.connected) return <Badge tone="ok">{t('mqttSettings.connected')}</Badge>
  return <Badge tone="err">{t('mqttSettings.notConnected')}</Badge>
}

/** Paramètres → MQTT / Home Assistant. */
export function MqttSettings() {
  const demo = useIsDemo()
  const available = useCapability('mqtt') === true
  const viewerReason = useReadOnly()
  const view = useAsync(() => (demo || !available ? Promise.resolve(null) : getMqtt()), [demo, available])
  const [form, setForm] = useState<Form | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [saved, setSaved] = useState<MqttView | null>(null)

  if (demo) return <p className="px-5 py-4 text-sm text-muted">{t('mqttSettings.mQTTSettingsAreNotAvailable')}</p>
  if (!available) return <p className="px-5 py-4 text-sm text-muted">{t('mqttSettings.thisServerDoesNotAllow')}</p>
  if (view.error) return <ErrorState error={view.error} onRetry={view.reload} compact />
  const v = saved ?? view.data
  if (!v) return <LoadingState compact />
  const f = form ?? toForm(v)
  const set = (patch: Partial<Form>) => {
    setForm({ ...f, ...patch })
    setError(null)
  }
  const port = Number(f.port)
  const clips = clipsOf(f)
  const problems = [
    f.enabled && !f.host.trim() && t('mqttSettings.theBrokerAddressIsRequired'),
    (!Number.isInteger(port) || port < 1 || port > 65535) && t('mqttSettings.thePortMustBeBetween'),
    !f.client_id.trim() && t('mqttSettings.theClientIdentifierIsRequired'),
    !topicOk(f.topic_prefix.trim()) && t('mqttSettings.topicPrefixNoNorAt'),
    f.discovery && !topicOk(f.discovery_prefix.trim()) && t('mqttSettings.invalidDiscoveryPrefix'),
    f.password && !f.username.trim() && t('mqttSettings.aPasswordNeedsAUser'),
    f.tls && f.caFile.trim() && !f.caFile.trim().startsWith('/') && t('mqttSettings.theCertificateMustBeAn'),
    clips.before_s === null && t('mqttSettings.clipsSecondsBeforeFrom0'),
    clips.after_s === null && t('mqttSettings.clipsSecondsAfterFrom0'),
    clips.max_s === null && t('mqttSettings.clipsLongestClipFrom5'),
    clips.max_mb === null && t('mqttSettings.clipsLargestClipFrom1'),
    clips.retention_days === null && t('mqttSettings.clipsKeptFrom1To'),
    !baseOk(f.clipBase.trim()) && t('mqttSettings.clipsHttpOrHttpsAddress'),
  ].filter(Boolean) as string[]

  const save = async () => {
    setBusy(true)
    setError(null)
    try {
      const input: MqttInput = {
        enabled: f.enabled,
        host: f.host.trim(),
        port,
        tls: f.tls,
        ca_file: f.tls && f.caFile.trim() ? f.caFile.trim() : null,
        username: f.username.trim() || null,
        // null keeps the stored password; "" removes it.
        password: f.clearPassword ? '' : f.password || null,
        client_id: f.client_id.trim(),
        topic_prefix: f.topic_prefix.trim(),
        discovery: f.discovery,
        discovery_prefix: f.discovery_prefix.trim(),
        // Checked above: every field is a number.
        clips: clips as EventClips,
      }
      const result = await setMqtt(input)
      setSaved(result)
      setForm(null)
      // The connection takes a moment: refresh the status shortly after.
      window.setTimeout(() => void getMqtt().then(setSaved, () => undefined), 2500)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-4 px-5 py-4">
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <Status v={v} />
        {v.enabled && !v.connected && v.error && <span className="text-xs text-err">{v.error}</span>}
        {!v.managed && <span className="text-xs text-muted">{t('mqttSettings.currentSettingsComeFromConfig')}</span>}
      </div>

      <label className="flex items-start gap-2 text-sm">
        <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={f.enabled} onChange={(e) => set({ enabled: e.target.checked })} />
        <span>
          {t('mqttSettings.connectToAnMQTTBroker')}
          <span className="block text-xs text-muted">{t('mqttSettings.forExampleTheMosquittoBroker')}</span>
        </span>
      </label>

      <div className="grid gap-4 sm:grid-cols-[minmax(0,1fr)_120px]">
        <label className="text-xs font-medium text-muted">
          {t('mqttSettings.brokerAddress')}
          <input className={inputCls} value={f.host} placeholder="192.168.1.10" spellCheck={false} onChange={(e) => set({ host: e.target.value })} />
        </label>
        <label className="text-xs font-medium text-muted">
          {t('mqttSettings.port')}
          <input className={inputCls} inputMode="numeric" value={f.port} onChange={(e) => set({ port: e.target.value })} />
        </label>
        <label className="flex items-start gap-2 text-sm sm:col-span-2">
          <input
            type="checkbox"
            className="mt-0.5 size-4 accent-accent"
            checked={f.tls}
            onChange={(e) => set({ tls: e.target.checked, port: f.port === (f.tls ? '8883' : '1883') ? (e.target.checked ? '8883' : '1883') : f.port })}
          />
          <span>
            {t('mqttSettings.encryptedConnectionTLS')}
            <span className="block text-xs text-muted">{t('mqttSettings.usuallyPort8883TheBroker')}</span>
          </span>
        </label>
        {f.tls && (
          <label className="text-xs font-medium text-muted sm:col-span-2">
            {t('mqttSettings.authorityCertificateOptionalSelfSigned')}
            <input className={`${inputCls} font-mono`} value={f.caFile} placeholder="/home/user/mqtt-ca.crt" spellCheck={false} onChange={(e) => set({ caFile: e.target.value })} />
            <span className="mt-1 block font-normal">{t('mqttSettings.pathOfAPEMFile')}</span>
          </label>
        )}
        <label className="text-xs font-medium text-muted">
          {t('mqttSettings.user')}
          <input className={inputCls} value={f.username} autoComplete="off" onChange={(e) => set({ username: e.target.value })} />
        </label>
        <div />
        <label className="text-xs font-medium text-muted">
          {t('common.password')}
          <input
            className={inputCls}
            type="password"
            autoComplete="new-password"
            value={f.password}
            disabled={f.clearPassword}
            placeholder={v.has_password ? t('mqttSettings.unchangedLeaveEmptyToKeep') : t('common.none')}
            onChange={(e) => set({ password: e.target.value })}
          />
          {v.has_password && (
            <span className="mt-1 flex items-center gap-2 font-normal">
              <input type="checkbox" className="size-3.5 accent-accent" checked={f.clearPassword} onChange={(e) => set({ clearPassword: e.target.checked, password: '' })} />
              {t('mqttSettings.deleteTheSavedPassword')}
            </span>
          )}
        </label>
      </div>

      <details className="text-sm">
        <summary className="cursor-pointer text-xs text-muted hover:text-fg">{t('mqttSettings.advancedSettings')}</summary>
        <div className="mt-3 grid gap-4 sm:grid-cols-2">
          <label className="text-xs font-medium text-muted">
            {t('mqttSettings.clientIdentifier')}
            <input className={inputCls} value={f.client_id} onChange={(e) => set({ client_id: e.target.value })} />
          </label>
          <label className="text-xs font-medium text-muted">
            {t('mqttSettings.topicPrefix')}
            <input className={`${inputCls} font-mono`} value={f.topic_prefix} onChange={(e) => set({ topic_prefix: e.target.value })} />
          </label>
          <label className="flex items-start gap-2 text-sm sm:col-span-2">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={f.discovery} onChange={(e) => set({ discovery: e.target.checked })} />
            <span>
              {t('mqttSettings.homeAssistantDiscovery')}
              <span className="block text-xs text-muted">{t('mqttSettings.eachCameraAppearsAsA')}</span>
            </span>
          </label>
          <label className="text-xs font-medium text-muted">
            {t('mqttSettings.discoveryPrefix')}
            <input className={`${inputCls} font-mono`} value={f.discovery_prefix} disabled={!f.discovery} onChange={(e) => set({ discovery_prefix: e.target.value })} />
          </label>
        </div>
      </details>

      <details className="text-sm" open={v.clips.enabled ? true : undefined}>
        <summary className="cursor-pointer text-xs text-muted hover:text-fg">{t('mqttSettings.eventClipsHomeAssistantWebhooks')}</summary>
        <div className="mt-3 grid gap-4 sm:grid-cols-3">
          <label className="flex items-start gap-2 text-sm sm:col-span-3">
            <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={f.clips} onChange={(e) => set({ clips: e.target.checked })} />
            <span>
              {t('mqttSettings.makeAVideoClipOf')}
              <span className="block text-xs text-muted">
                {t(
                  'mqttSettings.afterTheEndOfThe',
                )}
              </span>
            </span>
          </label>
          <label className="text-xs font-medium text-muted">
            {t('mqttSettings.secondsBeforeTheStart')}
            <input className={inputCls} inputMode="numeric" value={f.clipBefore} disabled={!f.clips} onChange={(e) => set({ clipBefore: e.target.value })} />
          </label>
          <label className="text-xs font-medium text-muted">
            {t('mqttSettings.secondsAfterTheEnd')}
            <input className={inputCls} inputMode="numeric" value={f.clipAfter} disabled={!f.clips} onChange={(e) => set({ clipAfter: e.target.value })} />
          </label>
          <label className="text-xs font-medium text-muted">
            {t('mqttSettings.longestClipS')}
            <input className={inputCls} inputMode="numeric" value={f.clipMax} disabled={!f.clips} onChange={(e) => set({ clipMax: e.target.value })} />
          </label>
          <label className="text-xs font-medium text-muted">
            {t('mqttSettings.resolution')}
            <select className={inputCls} value={f.clipHeight} disabled={!f.clips} onChange={(e) => set({ clipHeight: Number(e.target.value) })}>
              {CLIP_HEIGHTS.map((h) => (
                <option key={h} value={h}>{h === 0 ? t('mqttSettings.theCameras') : `${h} ${t('mqttSettings.lines')}`}</option>
              ))}
            </select>
          </label>
          <label className="text-xs font-medium text-muted">
            {t('mqttSettings.largestClipMB')}
            <input className={inputCls} inputMode="numeric" value={f.clipMb} disabled={!f.clips} onChange={(e) => set({ clipMb: e.target.value })} />
          </label>
          <label className="text-xs font-medium text-muted">
            {t('mqttSettings.keptDays')}
            <input className={inputCls} inputMode="numeric" value={f.clipDays} disabled={!f.clips} onChange={(e) => set({ clipDays: e.target.value })} />
          </label>
          <label className="text-xs font-medium text-muted sm:col-span-3">
            {t('mqttSettings.addressOfRustNVRAsHome')}
            <input className={`${inputCls} font-mono`} value={f.clipBase} disabled={!f.clips} placeholder="http://192.168.1.20:8080" spellCheck={false} onChange={(e) => set({ clipBase: e.target.value })} />
            <span className="mt-1 block font-normal">{t('mqttSettings.withoutItTheClipAddress')}</span>
          </label>
        </div>
      </details>

      {error && <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{error}</p>}
      <SaveBar dirty={form !== null}>
        <Button variant="primary" icon={<Save className="size-4" />} disabledReason={viewerReason ?? problems[0] ?? (form === null ? t('common.noChange') : busy ? t('common.saving') : null)} onClick={() => void save()}>
          {t('mqttSettings.saveAndConnect')}
        </Button>
        <span className="text-xs text-muted">
          {t('mqttSettings.topics')}<code>{f.topic_prefix || 'rustnvr'}/&lt;caméra&gt;/motion</code>, <code>…/status</code>, <code>…/snapshot</code>, <code>…/motion_detection/set</code>{t('mqttSettings.oNOFF')}
        </span>
      </SaveBar>
    </div>
  )
}
