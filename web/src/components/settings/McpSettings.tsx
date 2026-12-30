import { Check, Copy, RefreshCw, Save } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { getAudit, getMcpSettings, setMcpSettings, type AuditEntry } from '../../api/endpoints'
import { useAuth, useReadOnly } from '../../auth/AuthGate'
import { DEMO_MCP_SETTINGS } from '../../data/demo/fixtures'
import { useIsDemo } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { formatDateTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import { Link } from '../../lib/router'
import type { McpLevel, McpSettings as Settings, McpSettingsInput } from '../../types/api'
import { Button } from '../ui/Button'
import { Badge } from '../ui/Card'
import { ErrorState, LoadingState } from '../ui/States'
import { Segmented } from '../ui/Tabs'
import { Switch } from '../ui/Switch'
import { AuditResult, describeAction } from './AuditLog'
import { SettingRow } from './SettingsSection'
import { SaveBar } from '../ui/Unsaved'

const LEVELS: McpLevel[] = ['read', 'act', 'admin']
const RANK: Record<McpLevel, number> = { read: 0, act: 1, admin: 2 }
const MIN_PX = 256
const MAX_PX = 1920

function levelLabel(level: McpLevel): string {
  if (level === 'read') return t('mcpSettings.levelRead')
  if (level === 'act') return t('mcpSettings.levelAct')
  return t('mcpSettings.levelAdmin')
}

function levelHelp(level: McpLevel): string {
  if (level === 'read') return t('mcpSettings.levelReadHelp')
  if (level === 'act') return t('mcpSettings.levelActHelp')
  return t('mcpSettings.levelAdminHelp')
}

/** A text to copy (address, command, configuration). */
function CopyBlock({ label, text }: { label: string; text: string }) {
  const [copied, setCopied] = useState(false)
  const copy = () => {
    void navigator.clipboard?.writeText(text).then(
      () => {
        setCopied(true)
        window.setTimeout(() => setCopied(false), 2000)
      },
      () => undefined,
    )
  }
  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-medium text-muted">{label}</span>
        <Button size="sm" icon={copied ? <Check className="size-3.5" /> : <Copy className="size-3.5" />} disabledReason={navigator.clipboard ? null : t('mcpSettings.copyingIsNotPossibleHere')} onClick={copy}>
          {copied ? t('mcpSettings.copied') : t('mcpSettings.copy')}
        </Button>
      </div>
      <pre className="overflow-x-auto rounded bg-bg-2 p-2 text-xs whitespace-pre-wrap select-all">{text}</pre>
    </div>
  )
}

/** The last tools that acted (activity log, `mcp:` lines). */
function RecentCalls() {
  const [entries, setEntries] = useState<AuditEntry[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const load = async () => {
    setBusy(true)
    setError(null)
    try {
      setEntries(await getAudit({ action: 'mcp:', limit: 10 }))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  useEffect(() => {
    void load()
  }, [])
  return (
    <div className="space-y-2 px-5 py-3.5">
      <div className="flex items-center justify-between gap-2">
        <div>
          <div className="text-sm font-medium">{t('mcpSettings.recentCalls')}</div>
          <div className="text-xs text-muted">{t('mcpSettings.recentCallsHelp')}</div>
        </div>
        <Button size="sm" icon={<RefreshCw className="size-3.5" />} disabledReason={busy ? t('common.loading') : null} onClick={() => void load()}>
          {t('mcpSettings.refresh')}
        </Button>
      </div>
      {error && <p className="text-sm text-err">{error}</p>}
      {entries === null ? (
        !error && <LoadingState compact />
      ) : entries.length === 0 ? (
        <p className="text-sm text-muted">{t('mcpSettings.noCallYet')}</p>
      ) : (
        <ul className="divide-y divide-line rounded-md border border-line text-sm">
          {entries.map((e) => (
            <li key={e.id} className="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
              <span className="tabular text-xs text-muted">{formatDateTime(e.at_ms)}</span>
              <span className="min-w-0 flex-1" title={e.action}>
                {describeAction(e.action)}
              </span>
              <span className="text-xs text-muted">{e.username ?? '—'}</span>
              <AuditResult entry={e} />
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

/** Paramètres → Intelligence artificielle → MCP: the server for AI assistants. */
export function McpSettings() {
  const demo = useIsDemo()
  const { user } = useAuth()
  const readOnly = useReadOnly()
  const admin = !user || user.role === 'admin'
  const loaded = useAsync(() => (demo ? Promise.resolve(DEMO_MCP_SETTINGS) : admin ? getMcpSettings() : Promise.resolve(null)), [demo, admin])
  const [settings, setSettings] = useState<Settings | null>(null)
  const [draft, setDraft] = useState<McpSettingsInput | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [done, setDone] = useState(false)
  useEffect(() => {
    if (loaded.data) {
      setSettings(loaded.data)
      const { enabled, level, disabled_tools, max_image_px } = loaded.data
      setDraft({ enabled, level, disabled_tools, max_image_px })
    }
  }, [loaded.data])

  if (!admin) return <p className="px-5 py-4 text-sm text-muted">{t('mcpSettings.forAdministratorsOnly')}</p>
  if (loaded.error && !settings) return <ErrorState compact error={loaded.error} onRetry={loaded.reload} />
  if (!settings || !draft) return <LoadingState compact />
  if (!settings.available) return <p className="px-5 py-4 text-sm text-muted">{t('mcpSettings.notAvailableWithoutAccounts')}</p>

  const saved: McpSettingsInput = { enabled: settings.enabled, level: settings.level, disabled_tools: settings.disabled_tools, max_image_px: settings.max_image_px }
  const changed = JSON.stringify(draft) !== JSON.stringify(saved)
  const sizeOk = Number.isInteger(draft.max_image_px) && draft.max_image_px >= MIN_PX && draft.max_image_px <= MAX_PX
  const locked = demo ? t('common.notAvailableInDemoMode') : readOnly
  const saveReason = locked ?? (busy ? t('common.saving') : !sizeOk ? t('mcpSettings.imageSizeRange', { min: MIN_PX, max: MAX_PX }) : !changed ? t('mcpSettings.nothingChanged') : null)
  const origin = window.location.origin
  const endpoint = `${origin}/api/v1/mcp`
  const claudeCode = `claude mcp add --transport http rustnvr ${endpoint} --header "Authorization: Bearer <${t('mcpSettings.tokenPlaceholder')}>"`
  const claudeDesktop = JSON.stringify(
    { mcpServers: { rustnvr: { command: 'rustnvr', args: ['mcp', '--url', origin], env: { RUSTNVR_TOKEN: `<${t('mcpSettings.tokenPlaceholder')}>` } } } },
    null,
    2,
  )
  // Through SSH, the bridge runs on the server and reaches RustNVR on the
  // loopback, where a self-signed certificate never matches the name: it is
  // accepted there. The token stays in a file of the server.
  const { protocol, hostname, port } = window.location
  const tls = protocol === 'https:'
  const local = `${protocol}//127.0.0.1${port ? `:${port}` : ''}`
  const remote = `RUSTNVR_TOKEN=$(cat ~/.rustnvr-token) rustnvr mcp --url ${local}${tls ? ' --insecure' : ''}`
  const claudeDesktopSsh = JSON.stringify({ mcpServers: { rustnvr: { command: 'ssh', args: [`<${t('mcpSettings.sshUserPlaceholder')}>@${hostname}`, remote] } } }, null, 2)

  const set = (change: Partial<McpSettingsInput>) => {
    setDraft({ ...draft, ...change })
    setDone(false)
  }
  const toggleTool = (name: string, on: boolean) =>
    set({ disabled_tools: on ? draft.disabled_tools.filter((n) => n !== name) : [...draft.disabled_tools, name].sort() })
  const save = async () => {
    setBusy(true)
    setError(null)
    setDone(false)
    try {
      const next = await setMcpSettings(draft)
      setSettings(next)
      setDraft({ enabled: next.enabled, level: next.level, disabled_tools: next.disabled_tools, max_image_px: next.max_image_px })
      setDone(true)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <SettingRow label={t('mcpSettings.enable')} help={t('mcpSettings.enableHelp')}>
        <Switch checked={draft.enabled} onChange={(enabled) => set({ enabled })} label={t('mcpSettings.enable')} disabledReason={locked} />
      </SettingRow>
      <SettingRow label={t('mcpSettings.highestLevel')} help={levelHelp(draft.level)}>
        {locked ? (
          <Badge>{levelLabel(draft.level)}</Badge>
        ) : (
          <Segmented label={t('mcpSettings.highestLevel')} options={LEVELS.map((value) => ({ value, label: levelLabel(value) }))} value={draft.level} onChange={(level) => set({ level })} />
        )}
      </SettingRow>
      {draft.level === 'admin' && <p className="px-5 pb-3 text-xs text-warn">{t('mcpSettings.adminNamesWarning')}</p>}
      <SettingRow label={t('mcpSettings.imageSize')} help={t('mcpSettings.imageSizeHelp')}>
        <input
          type="number"
          min={MIN_PX}
          max={MAX_PX}
          step={16}
          value={draft.max_image_px}
          disabled={locked !== null}
          title={locked ?? undefined}
          aria-label={t('mcpSettings.imageSize')}
          onChange={(e) => set({ max_image_px: Number(e.target.value) })}
          className="h-9 w-28 rounded-md border border-line bg-bg-2 px-2 text-sm tabular"
        />
      </SettingRow>
      <div className="space-y-2 px-5 py-3.5">
        <div>
          <div className="text-sm font-medium">{t('mcpSettings.tools')}</div>
          <div className="text-xs text-muted">{t('mcpSettings.toolsHelp')}</div>
        </div>
        <ul className="divide-y divide-line rounded-md border border-line">
          {settings.tools.map((tool) => {
            const above = RANK[tool.level] > RANK[draft.level]
            const on = !draft.disabled_tools.includes(tool.name)
            return (
              <li key={tool.name} className={`flex flex-wrap items-center gap-3 px-3 py-2 text-sm ${above ? 'opacity-50' : ''}`}>
                <input
                  type="checkbox"
                  checked={on}
                  disabled={locked !== null}
                  title={locked ?? (on ? t('mcpSettings.untickToTurnOff') : t('mcpSettings.tickToTurnOn'))}
                  aria-label={tool.title}
                  onChange={(e) => toggleTool(tool.name, e.target.checked)}
                />
                <span className="min-w-0 flex-1">
                  {tool.title} <code className="text-xs text-muted">{tool.name}</code>
                </span>
                {tool.destructive && <Badge tone="warn">{t('mcpSettings.destructive')}</Badge>}
                {above && <span className="text-xs text-muted">{t('mcpSettings.aboveTheLevel')}</span>}
                <Badge tone={tool.level === 'read' ? 'neutral' : tool.level === 'act' ? 'info' : 'err'}>{levelLabel(tool.level)}</Badge>
              </li>
            )
          })}
        </ul>
        <p className="text-xs text-muted">{t('mcpSettings.neverOffered')}</p>
      </div>
      <SaveBar dirty={changed} className="px-5 py-3.5">
        <Button variant="primary" icon={<Save className="size-4" />} disabledReason={saveReason} onClick={() => void save()}>
          {t('mcpSettings.save')}
        </Button>
        {done && <span className="text-sm text-ok">{t('mcpSettings.saved')}</span>}
        {error && <span className="text-sm text-err">{error}</span>}
      </SaveBar>
      <div className="space-y-3 px-5 py-3.5">
        <div>
          <div className="text-sm font-medium">{t('mcpSettings.connectAnAssistant')}</div>
          <div className="text-xs text-muted">
            {t('mcpSettings.connectHelp')}{' '}
            <Link to="/settings?section=users" className="text-accent hover:underline">
              {t('mcpSettings.createAToken')}
            </Link>
          </div>
        </div>
        <CopyBlock label={t('mcpSettings.endpoint')} text={endpoint} />
        <CopyBlock label={t('mcpSettings.claudeCode')} text={claudeCode} />
        <CopyBlock label={t('mcpSettings.claudeDesktop')} text={claudeDesktop} />
        <p className="text-xs text-muted">{t('mcpSettings.selfSignedHelp')}</p>
        <CopyBlock label={t('mcpSettings.claudeDesktopSsh')} text={claudeDesktopSsh} />
        <p className="text-xs text-muted">{t('mcpSettings.claudeDesktopSshHelp')}</p>
        <p className="text-xs text-muted">{t('mcpSettings.localNetworkOnly', { versions: settings.protocol_versions.join(', ') })}</p>
      </div>
      {!demo && <RecentCalls />}
    </>
  )
}
