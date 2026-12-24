import { Save } from 'lucide-react'
import { useState } from 'react'
import { describeError } from '../../api/client'
import { useReadOnly } from '../../auth/AuthGate'
import { getSettings, setSettings } from '../../api/endpoints'
import { useCapability, useData, useIsDemo } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { useInHomeAssistant } from '../../hooks/useHomeAssistant'
import { t } from '../../lib/i18n'
import { restreamHost } from '../../lib/restream'
import type { GeneralSettings, RestreamSettings as Restream } from '../../types/api'

/** What is being edited: the settings, and a new password (empty: unchanged). */
type Draft = Restream & { password: string }
import { Button } from '../ui/Button'
import { ErrorState, LoadingState } from '../ui/States'
import { ConfigKey } from './SettingsSection'
import { SaveBar } from '../ui/Unsaved'

const DEFAULT_PORT = 8554

/** Port of a listening address (`127.0.0.1:8554`, `[::]:8554`), or null. */
function portOf(listen: string): number | null {
  const m = /:(\d{1,5})$/.exec(listen.trim())
  const port = m ? Number(m[1]) : NaN
  return Number.isInteger(port) && port >= 1 && port <= 65535 ? port : null
}

/** Whether the address only listens on the server itself. */
function isLocal(listen: string): boolean {
  const host = listen.trim().replace(/:\d+$/, '')
  return host === '127.0.0.1' || host === '[::1]' || host.startsWith('127.')
}

/** RTSP republication of the cameras (`[restream]`, saved in settings.ui.toml). */
export function RestreamSettings() {
  const demo = useIsDemo()
  const writable = useCapability('settings_write') === true
  const viewerReason = useReadOnly()
  const { reloadCapabilities } = useData()
  const inHomeAssistant = useInHomeAssistant()
  const loaded = useAsync(() => (demo || !writable ? Promise.resolve(null) : getSettings()), [demo, writable])
  const [saved, setSaved] = useState<GeneralSettings | null>(null)
  const [draft, setDraft] = useState<Draft | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  if (demo) return <p className="px-5 py-4 text-sm text-muted">{t('restreamSettings.cannotBeChangedInDemo')}</p>
  if (!writable) return <p className="px-5 py-4 text-sm text-muted">{t('common.thisServerDoesNotAllow')}</p>
  if (loaded.error) return <ErrorState error={loaded.error} onRetry={loaded.reload} compact />
  const s = saved ?? loaded.data
  if (!s) return <LoadingState compact />
  const current = s.restream
  if (!current) return <p className="px-5 py-4 text-sm text-muted">{t('restreamSettings.thisServerCannotRepublishThe')}</p>

  const r: Draft = draft ?? { ...current, password: '' }
  // A server from before passwords: fields absent.
  const user = (r.username ?? '').trim()
  const withPassword = user !== '' && (r.password !== '' || (current.has_password === true && user === (current.username ?? '')))
  const edit = (patch: Partial<Draft>) => {
    setDraft({ ...r, ...patch })
    setError(null)
  }
  const local = isLocal(r.listen)
  const port = portOf(r.listen)
  const changed = draft !== null && JSON.stringify(draft) !== JSON.stringify({ ...current, password: '' })
  const invalid =
    port === null
      ? t('restreamSettings.listeningAddressLike1270')
      : !Number.isInteger(r.max_clients) || r.max_clients < 1 || r.max_clients > 256
        ? t('restreamSettings.simultaneousClientsBetween1And')
        : !Number.isInteger(r.max_clients_per_address ?? 8) || (r.max_clients_per_address ?? 8) < 1 || (r.max_clients_per_address ?? 8) > r.max_clients
          ? t('restreamSettings.clientsPerAddressBetween1')
          : /[:"]/.test(user)
            ? t('restreamSettings.userNameWithoutOrQuotation')
            : user !== '' && !withPassword
              ? t('restreamSettings.aPasswordIsRequiredWith')
              : r.enabled && !local && !withPassword && !r.allow_unauthenticated_remote
                ? t('restreamSettings.toListenOnTheNetwork')
                : null

  const save = async () => {
    setBusy(true)
    setError(null)
    try {
      // Fresh settings, so that changes made in other sections are kept.
      const now = await getSettings()
      const result = await setSettings({
        recording: now.recording,
        motion: now.motion,
        live_transcode: now.live_transcode,
        live_max_bitrate_kbps: now.live_max_bitrate_kbps,
        low_space_percent: now.low_space_percent,
        restream: {
          enabled: r.enabled,
          listen: r.listen.trim(),
          max_clients: r.max_clients,
          max_clients_per_address: r.max_clients_per_address ?? 8,
          // The agreement is only kept while it is needed.
          allow_unauthenticated_remote: r.allow_unauthenticated_remote && !local && !withPassword,
          username: user || null,
          // Absent: the stored password is kept.
          ...(user && r.password ? { password: r.password } : {}),
        },
      })
      setSaved(result)
      setDraft(null)
      // The camera pages show the addresses.
      reloadCapabilities()
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  const served = current.enabled && !s.restream_error
  const servedPort = portOf(current.listen) ?? DEFAULT_PORT
  const base = `rtsp://${restreamHost(isLocal(current.listen))}:${servedPort}`
  const input = 'mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent'

  return (
    <div className="space-y-3 px-5 py-4">
      <div>
        <h3 className="text-sm font-semibold">{t('restreamSettings.rTSPRepublication')}</h3>
        <p className="mt-1 text-xs text-muted">
          {t(
            'restreamSettings.homeAssistantFrigateVLCRead',
          )}{' '}
          <ConfigKey name="[restream]" />
        </p>
      </div>
      <label className="flex items-start gap-2 text-sm">
        <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={r.enabled} onChange={(e) => edit({ enabled: e.target.checked })} />
        <span>
          {t('restreamSettings.republishTheCameraStreamsOver')}
          <span className="block text-xs text-muted">{t('restreamSettings.rTPInsideTheRTSPConnection')}</span>
        </span>
      </label>
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="text-xs font-medium text-muted">
          {t('restreamSettings.listeningAddress')}
          <input className={input} value={r.listen} spellCheck={false} onChange={(e) => edit({ listen: e.target.value })} />
          <span className="mt-1 block font-normal">
            {t('restreamSettings.t1270018554')} <ConfigKey name="restream.listen" />
          </span>
        </label>
        <label className="text-xs font-medium text-muted">
          {t('restreamSettings.simultaneousClientsMax')}
          <input className={input} inputMode="numeric" value={Number.isNaN(r.max_clients) ? '' : String(r.max_clients)} onChange={(e) => edit({ max_clients: e.target.value === '' ? NaN : Number(e.target.value) })} />
          <span className="mt-1 block font-normal">
            {t('restreamSettings.eachClientReceivesTheBit')} <ConfigKey name="restream.max_clients" />
          </span>
        </label>
        <label className="text-xs font-medium text-muted">
          {t('restreamSettings.userNameOptional')}
          <input className={input} value={r.username ?? ''} spellCheck={false} autoComplete="off" onChange={(e) => edit({ username: e.target.value })} />
          <span className="mt-1 block font-normal">
            {t('restreamSettings.askedToProgramsReadingThe')} <ConfigKey name="restream.username" />
          </span>
        </label>
        <label className="text-xs font-medium text-muted">
          {t('common.password')}
          <input
            className={input}
            type="password"
            value={r.password}
            disabled={user === ''}
            autoComplete="new-password"
            placeholder={current.has_password && user === (current.username ?? '') ? t('restreamSettings.unchanged') : ''}
            onChange={(e) => edit({ password: e.target.value })}
          />
          <span className="mt-1 block font-normal">{t('restreamSettings.neverShownAgainNorReturned')}</span>
        </label>
        <label className="text-xs font-medium text-muted">
          {t('restreamSettings.clientsPerAddressMax')}
          <input className={input} inputMode="numeric" value={Number.isNaN(r.max_clients_per_address) ? '' : String(r.max_clients_per_address ?? 8)} onChange={(e) => edit({ max_clients_per_address: e.target.value === '' ? NaN : Number(e.target.value) })} />
          <span className="mt-1 block font-normal">
            {t('restreamSettings.oneMachineCannotTakeEvery')} <ConfigKey name="restream.max_clients_per_address" />
          </span>
        </label>
      </div>
      {!local && port !== null && !withPassword && (
        <label className="flex items-start gap-2 rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-sm">
          <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={r.allow_unauthenticated_remote} onChange={(e) => edit({ allow_unauthenticated_remote: e.target.checked })} />
          <span>
            {t('restreamSettings.withoutAGeneralPasswordI')}
            <span className="block text-xs text-muted">
              {t('restreamSettings.keepItToATrusted')} <ConfigKey name="restream.allow_unauthenticated_remote" />
            </span>
          </span>
        </label>
      )}
      {s.restream_error && current.enabled && <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{t('restreamSettings.theRepublicationDidNotStart')}{s.restream_error}</p>}
      {served && (
        <p className="text-xs text-muted">
          {t('restreamSettings.runningAddresses')}
          <code>{base}/&lt;{t('restreamSettings.cameraId')}&gt;</code>
          {t('restreamSettings.mainStreamAnd')}
          <code>{base}/&lt;{t('restreamSettings.id')}&gt;/sub</code>
          {t('restreamSettings.subStreamTheyAreShown')}
          {isLocal(current.listen) && t('restreamSettings.usableFromThisMachineOnly')}
        </p>
      )}
      {inHomeAssistant && <p className="rounded-md border border-warn/40 bg-warn/10 px-3 py-2 text-xs text-warn">{t('restreamSettings.homeAssistantPort', { port: portOf(r.listen) ?? DEFAULT_PORT })}</p>}
      {error && <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{error}</p>}
      <SaveBar dirty={changed}>
        <Button
          variant="primary"
          icon={<Save className="size-4" />}
          disabledReason={viewerReason ? viewerReason : invalid ? invalid : !changed ? t('common.noChange') : busy ? t('common.applying') : null}
          onClick={() => void save()}
        >
          {t('common.save')}
        </Button>
        <span className="text-xs text-muted">{t('restreamSettings.appliedAtOnceWithoutRestart')}</span>
      </SaveBar>
    </div>
  )
}
