import { RefreshCw } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { getAudit, type AuditEntry } from '../../api/endpoints'
import { useAuth } from '../../auth/AuthGate'
import { useIsDemo } from '../../data/DataContext'
import { formatDateTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import { Button } from '../ui/Button'
import { Badge } from '../ui/Card'
import { LoadingState } from '../ui/States'

/** Lines asked for at a time. */
const PAGE = 100

/** What an action of the log is, in words: `login`, or `METHOD /path` of a request. */
const ACTIONS: [RegExp, (m: RegExpMatchArray) => string][] = [
  [/^login$/, () => t('common.signIn')],
  [/^login_failed$/, () => t('auditLog.signInRefused')],
  [/^POST \/auth\/logout$/, () => t('auditLog.signOut')],
  [/^POST \/auth\/setup$/, () => t('auditLog.firstAdministratorCreated')],
  [/^PUT \/auth\/password$/, () => t('auditLog.ownPasswordChanged')],
  [/^POST \/users$/, () => t('auditLog.accountCreated')],
  [/^PUT \/users\/(.+)$/, (m) => t('auditLog.accountMChanged', { m: m[1] })],
  [/^DELETE \/users\/(.+)$/, (m) => t('auditLog.accountMDeleted', { m: m[1] })],
  [/^POST \/cameras$/, () => t('auditLog.cameraAdded')],
  [/^PUT \/cameras\/([^/]+)$/, (m) => t('auditLog.cameraMChanged', { m: m[1] })],
  [/^DELETE \/cameras\/([^/]+)$/, (m) => t('auditLog.cameraMDeleted', { m: m[1] })],
  [/^POST \/cameras\/([^/]+)\/export$/, (m) => t('auditLog.clipExportedM', { m: m[1] })],
  [/^PUT \/cameras\/([^/]+)\/motion$/, (m) => t('auditLog.detectionSettingsM', { m: m[1] })],
  [/^POST \/cameras\/([^/]+)\/reboot$/, (m) => t('auditLog.cameraMRestarted', { m: m[1] })],
  [/^PUT \/cameras\/([^/]+)\/pause$/, (m) => t('auditLog.cameraMPausedOrResumed', { m: m[1] })],
  [/^PUT \/cameras\/([^/]+)\/audio$/, (m) => t('auditLog.soundRecordingM', { m: m[1] })],
  [/^POST \/cameras\/([^/]+)\/presence\/reset$/, (m) => t('auditLog.presenceCountResetM', { m: m[1] })],
  [/^POST \/cameras\/([^/]+)\/ptz\/presets$/, (m) => t('auditLog.pTZPresetSavedM', { m: m[1] })],
  [/^DELETE \/cameras\/([^/]+)\/ptz\/presets\/.+$/, (m) => t('auditLog.pTZPresetDeletedM', { m: m[1] })],
  [/^PUT \/settings$/, () => t('auditLog.generalSettingsChanged')],
  [/^PUT \/mqtt$/, () => t('auditLog.mQTTSettingsChanged')],
  [/^PUT \/ai$/, () => t('auditLog.aISettingsChanged')],
  [/^POST \/ai\/models\/(.+)$/, (m) => t('auditLog.aIModelMDownloaded', { m: m[1] })],
  [/^POST \/ai\/replay$/, () => t('auditLog.aIReplayedOnKeptPictures')],
  [/^DELETE \/ai\/captures\/([^/]+)\/(.+)$/, (m) => t('auditLog.keptPicturesDeletedMM2', { m: m[1], m2: m[2] })],
  [/^PUT \/webhooks$/, () => t('auditLog.webhooksChanged')],
  [/^PUT \/updates$/, () => t('auditLog.updateCheckTurnedOnOr')],
  [/^PUT \/detection\/pause$/, () => t('auditLog.detectionPausedOrResumed')],
  [/^POST \/storage\/destinations$/, () => t('auditLog.storageDestinationAdded')],
  [/^PUT \/storage\/destinations\/(.+)$/, (m) => t('auditLog.storageDestinationMChanged', { m: m[1] })],
  [/^DELETE \/storage\/destinations\/(.+)$/, (m) => t('auditLog.storageDestinationMDeleted', { m: m[1] })],
  [/^POST \/backup$/, () => t('auditLog.configurationBackupDownloaded')],
  [/^POST \/backup\/restore$/, () => t('auditLog.configurationRestored')],
  [/^POST \/protected$/, () => t('auditLog.recordingsProtected')],
  [/^DELETE \/protected\/.+$/, () => t('auditLog.protectionRemoved')],
  [/^POST \/cameras\/([^/]+)\/events$/, (m) => t('auditLog.manualEventM', { m: m[1] })],
  [/^PUT \/mcp\/settings$/, () => t('auditLog.mcpSettingsChanged')],
  [/^mcp:(.+)$/, (m) => t('auditLog.mcpToolM', { m: m[1] })],
]

/** An action of the log in words (the MCP settings list their own lines too). */
export function describeAction(action: string): string {
  for (const [pattern, text] of ACTIONS) {
    const m = action.match(pattern)
    if (m) return text(m)
  }
  return action
}

/** Done, refused or failed, as a badge. */
export function AuditResult({ entry }: { entry: AuditEntry }) {
  if (entry.status < 400) return <Badge tone="ok">{t('auditLog.done')}</Badge>
  if (entry.status === 401 || entry.status === 403) return <Badge tone="err">{t('auditLog.refused')}</Badge>
  return <Badge tone="warn">{t('auditLog.failedStatus', { status: entry.status })}</Badge>
}

/** Paramètres → Activité des comptes: who signed in and who changed what. */
export function AuditLog() {
  const demo = useIsDemo()
  const { user } = useAuth()
  const [entries, setEntries] = useState<AuditEntry[] | null>(null)
  const [more, setMore] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const allowed = !demo && user?.role !== 'viewer'

  const load = useCallback(async (after: AuditEntry[] | null) => {
    setBusy(true)
    setError(null)
    try {
      const last = after?.[after.length - 1]
      const page = await getAudit({ before: last?.id, limit: PAGE })
      setEntries([...(after ?? []), ...page])
      setMore(page.length === PAGE)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }, [])
  useEffect(() => {
    if (allowed) void load(null)
  }, [allowed, load])

  if (demo) return <p className="px-5 py-4 text-sm text-muted">{t('common.notAvailableInDemoMode2')}</p>
  if (!allowed) return <p className="px-5 py-4 text-sm text-muted">{t('auditLog.theActivityLogIsFor')}</p>
  return (
    <div className="space-y-3 px-5 py-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-xs text-muted">
          {t(
            'auditLog.signInsRefusedOnesToo',
          )}
        </p>
        <Button size="sm" icon={<RefreshCw className="size-3.5" />} disabledReason={busy ? t('common.loading') : null} onClick={() => void load(null)}>
          {t('auditLog.refresh')}
        </Button>
      </div>
      {error && <p className="text-sm text-err">{error}</p>}
      {!entries ? (
        !error && <LoadingState compact />
      ) : entries.length === 0 ? (
        <p className="text-sm text-muted">{t('auditLog.nothingYet')}</p>
      ) : (
        <div className="overflow-x-auto rounded-md border border-line">
          <table className="w-full text-left text-sm">
            <thead className="text-xs text-muted">
              <tr className="border-b border-line">
                <th className="px-3 py-2 font-medium">{t('auditLog.date')}</th>
                <th className="px-3 py-2 font-medium">{t('auditLog.account')}</th>
                <th className="px-3 py-2 font-medium">{t('auditLog.action')}</th>
                <th className="px-3 py-2 font-medium">{t('auditLog.result')}</th>
                <th className="px-3 py-2 font-medium">{t('auditLog.address')}</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {entries.map((e) => (
                <tr key={e.id}>
                  <td className="whitespace-nowrap px-3 py-2 text-muted">{formatDateTime(e.at_ms)}</td>
                  <td className="px-3 py-2 font-medium">{e.username ?? '—'}</td>
                  <td className="px-3 py-2" title={e.action}>{describeAction(e.action)}</td>
                  <td className="px-3 py-2"><AuditResult entry={e} /></td>
                  <td className="whitespace-nowrap px-3 py-2 text-muted"><code>{e.client || '—'}</code></td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {entries && more && (
        <Button size="sm" disabledReason={busy ? t('common.loading') : null} onClick={() => void load(entries)}>
          {t('auditLog.older')}
        </Button>
      )}
    </div>
  )
}
