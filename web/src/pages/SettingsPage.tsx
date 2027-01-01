import { useEffect, useState, type ReactNode } from 'react'
import { ConfigKey, SettingRow, SettingsSection } from '../components/settings/SettingsSection'
import { AiSettings } from '../components/settings/AiSettings'
import { AuditLog } from '../components/settings/AuditLog'
import { useIsViewer, useReadOnly } from '../auth/AuthGate'
import { describeError } from '../api/client'
import { setServerLanguage } from '../api/endpoints'
import { BackupSettings } from '../components/settings/BackupSettings'
import { GeneralSettingsForm } from '../components/settings/GeneralSettingsForm'
import { JourneySettingsForm } from '../components/settings/JourneySettings'
import { RestreamSettings } from '../components/settings/RestreamSettings'
import { LogsViewer } from '../components/settings/LogsViewer'
import { McpSettings } from '../components/settings/McpSettings'
import { MqttSettings } from '../components/settings/MqttSettings'
import { PowerControls } from '../components/settings/PowerControls'
import { StorageSettings } from '../components/settings/StorageSettings'
import { UsageStats } from '../components/settings/UsageStats'
import { UsersSettings } from '../components/settings/UsersSettings'
import { WebhooksSettings } from '../components/settings/WebhooksSettings'
import { SoundsSettings } from '../components/settings/SoundsSettings'
import { PageHeader } from '../components/ui/Card'
import { useCapability, useData, useIsDemo, useLive } from '../data/DataContext'
import { formatBytes, formatDuration, formatNumber, formatPercent } from '../lib/format'
import type { Capabilities, SystemInfo } from '../types/api'
import { navigate, useLocation } from '../lib/router'
import { leave } from '../lib/unsaved'
import { useTheme } from '../lib/theme'
import { ACCENT_PRESETS, accentColors, useAccent } from '../lib/accent'
import { HOME_PAGES, useHomePage } from '../lib/home'
import { useDesktopChoice } from '../lib/desktop'
import { GroupedNav, type NavGroup } from '../components/ui/GroupedNav'
import { Segmented, Tabs } from '../components/ui/Tabs'
import { lang, languageChoices, serverLanguage, setLang, t, type LanguageChoice } from '../lib/i18n'

type Category =
  | 'backup'
  | 'webhooks'
  | 'general'
  | 'recording'
  | 'motion'
  | 'journeys'
  | 'sounds'
  | 'ai'
  | 'storage'
  | 'mqtt'
  | 'live'
  | 'restream'
  | 'https'
  | 'users'
  | 'audit'
  | 'logs'
  | 'usage'
  | 'system'

type Group = NavGroup<Category>

const GROUPS: Group[] = [
  {
    id: 'video',
    title: t('settings.groupVideo'),
    items: [
      { key: 'recording', label: t('settings.recording'), words: t('settings.wordsRecording') },
      { key: 'motion', label: t('common.motionDetection'), words: t('settings.wordsMotion') },
      { key: 'ai', label: t('settings.artificialIntelligence'), words: t('settings.wordsAi') },
      { key: 'journeys', label: t('settings.journeys'), words: t('settings.wordsJourneys') },
      { key: 'sounds', label: t('settings.sounds'), words: t('settings.wordsSounds') },
    ],
  },
  {
    id: 'storage',
    title: t('settings.groupStorage'),
    items: [
      { key: 'storage', label: t('settings.storagePoints'), words: t('settings.wordsStorage') },
      { key: 'backup', label: t('settings.backup'), words: t('settings.wordsBackup') },
    ],
  },
  {
    id: 'connections',
    title: t('settings.groupConnections'),
    items: [
      { key: 'mqtt', label: 'Home Assistant / MQTT', words: t('settings.wordsMqtt') },
      { key: 'webhooks', label: t('settings.webhooks'), words: t('settings.wordsWebhooks') },
      { key: 'live', label: t('settings.liveVideo'), words: t('settings.wordsLive') },
      { key: 'restream', label: t('settings.rtspRepublication'), words: t('settings.wordsRestream') },
      { key: 'https', label: t('settings.accessAndHttps'), words: t('settings.wordsHttps') },
    ],
  },
  {
    id: 'accounts',
    title: t('settings.groupAccounts'),
    items: [
      { key: 'users', label: t('settings.users'), words: t('settings.wordsUsers') },
      { key: 'audit', label: t('settings.accountActivity'), words: t('settings.wordsAudit') },
    ],
  },
  {
    id: 'system',
    title: t('settings.groupSystem'),
    items: [
      { key: 'general', label: t('settings.general'), words: t('settings.wordsInterface') },
      { key: 'system', label: t('settings.system'), words: t('settings.wordsSystem') },
      { key: 'usage', label: t('settings.statistics'), words: t('settings.wordsUsage') },
      { key: 'logs', label: t('settings.logs'), words: t('settings.wordsLogs') },
    ],
  },
]

/** Categories that were split or moved: an old link (`?section=`) still lands somewhere. */
const MOVED: Record<string, Category> = { network: 'live', cameras: 'recording' }

function ThemeSetting() {
  const [theme, setTheme] = useTheme()
  return (
    <Segmented
      label={t('settings.theme')}
      options={[
        { value: 'dark' as const, label: t('settings.dark') },
        { value: 'light' as const, label: t('settings.light') },
        { value: 'system' as const, label: t('settings.system') },
      ]}
      value={theme}
      onChange={setTheme}
    />
  )
}

const PRESET_LABELS: Record<string, string> = {
  copper: t('settings.copper'),
  blue: t('settings.blue'),
  teal: t('settings.teal'),
  green: t('settings.green'),
  violet: t('settings.violet'),
  rose: t('settings.pink'),
}

/** Accent color: a preset, or any color picked. */
function AccentSetting() {
  const [accent, setAccent] = useAccent()
  const custom = accent.startsWith('#')
  const light = document.documentElement.dataset.theme === 'light'
  return (
    <div className="flex flex-wrap items-center gap-2" role="radiogroup" aria-label={t('settings.color')}>
      {ACCENT_PRESETS.map((p) => {
        const on = accent === p.id
        return (
          <button
            key={p.id}
            type="button"
            role="radio"
            aria-checked={on}
            title={PRESET_LABELS[p.id]}
            aria-label={PRESET_LABELS[p.id]}
            onClick={() => setAccent(p.id)}
            className={`size-8 rounded-full border-2 ${on ? 'border-fg' : 'border-transparent'}`}
            style={{ background: accentColors(p.id, light).accent }}
          />
        )
      })}
      <label className={`relative inline-flex h-8 items-center gap-2 rounded-full border-2 px-2 text-xs ${custom ? 'border-fg' : 'border-line'}`}>
        <span className="size-5 rounded-full border border-line" style={{ background: custom ? accentColors(accent, light).accent : 'conic-gradient(#e08a4e, #5b9cf2, #4cc38a, #a78bfa, #f27aaf, #e08a4e)' }} aria-hidden />
        {t('settings.other')}
        <input
          type="color"
          aria-label={t('settings.pickAColor')}
          className="absolute inset-0 cursor-pointer opacity-0"
          value={custom ? accent : '#e08a4e'}
          onChange={(e) => setAccent(e.target.value.toLowerCase())}
        />
      </label>
    </div>
  )
}

/**
 * English and the languages with a translation file (served with the
 * interface or added next to the configuration), each named by its file.
 */
function LanguageSetting() {
  const [choices, setChoices] = useState<LanguageChoice[] | null>(null)
  useEffect(() => {
    let alive = true
    void languageChoices().then((c) => alive && setChoices(c))
    return () => {
      alive = false
    }
  }, [])
  if (!choices) return null
  if (choices.length <= 2) {
    return <Segmented label={t('settings.language')} options={choices.map((c) => ({ value: c.code, label: c.name }))} value={lang()} onChange={setLang} />
  }
  return (
    <select aria-label={t('settings.language')} className="h-8 rounded-md border border-line bg-bg-2 px-2 text-sm" value={lang()} onChange={(e) => setLang(e.target.value)}>
      {choices.map((c) => (
        <option key={c.code} value={c.code}>
          {c.percent === null ? c.name : `${c.name} · ${c.percent} %`}
        </option>
      ))}
    </select>
  )
}

/**
 * The language of RustNVR itself (`web.language`, kept by the server): the
 * names of the Home Assistant entities, and the language of browsers that
 * have not chosen one. Administrators only.
 */
function ServerLanguageSetting() {
  const [choices, setChoices] = useState<LanguageChoice[] | null>(null)
  const [value, setValue] = useState<string | null | undefined>(undefined)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    let alive = true
    void Promise.all([languageChoices(), serverLanguage()]).then(([c, s]) => {
      if (alive) {
        setChoices(c)
        setValue(s)
      }
    })
    return () => {
      alive = false
    }
  }, [])
  if (!choices || value === undefined) return null
  const change = async (next: string) => {
    setBusy(true)
    setError(null)
    try {
      setValue((await setServerLanguage(next || null)).server ?? null)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="space-y-1">
      <select
        aria-label={t('settings.serverLanguage')}
        className="h-8 rounded-md border border-line bg-bg-2 px-2 text-sm"
        value={value ?? ''}
        disabled={busy}
        title={busy ? t('common.saving') : undefined}
        onChange={(e) => void change(e.target.value)}
      >
        <option value="">{t('settings.serverLanguageNotChosen')}</option>
        {choices.map((c) => (
          <option key={c.code} value={c.code}>
            {c.name}
          </option>
        ))}
      </select>
      {error && <p className="text-xs text-err">{error}</p>}
    </div>
  )
}

function DesktopSetting() {
  const [desktop, setDesktop] = useDesktopChoice()
  return (
    <Segmented
      label={t('settings.layout')}
      options={[
        { value: 'pages' as const, label: t('settings.layoutPages') },
        { value: 'desktop' as const, label: t('settings.layoutDesktop') },
      ]}
      value={desktop ? 'desktop' : 'pages'}
      onChange={(v) => setDesktop(v === 'desktop')}
    />
  )
}

function HomePageSetting() {
  const [home, setHome] = useHomePage()
  return (
    <select aria-label={t('settings.homePage')} className="h-8 rounded-md border border-line bg-bg-2 px-2 text-sm" value={home} onChange={(e) => setHome(e.target.value)}>
      {HOME_PAGES.map((p) => (
        <option key={p.to} value={p.to}>
          {p.label}
        </option>
      ))}
    </select>
  )
}

/** A viewer account changes nothing: its preferences and its password only. */
const VIEWER_GROUPS: Group[] = [
  { id: 'accounts', title: t('settings.groupAccounts'), items: [{ key: 'users', label: t('settings.myAccount'), words: t('settings.wordsUsers') }] },
  { id: 'system', title: t('settings.groupSystem'), items: [{ key: 'general', label: t('settings.general'), words: t('settings.wordsInterface') }] },
]

const FILE_NOTE = t('settings.theseSettingsAreChangedIn')

/** How long RustNVR waits for a camera: read only, set in config.toml (once the « Caméras » category). */
function CameraDelays() {
  const rows: [string, string, string][] = [
    [t('settings.connectionTimeout'), t('settings.t10SByDefault'), 'main.connect_timeout_seconds'],
    [t('settings.stalledStreamDetection'), t('settings.t10SByDefault'), 'main.stall_timeout_seconds'],
    [t('settings.reconnection'), t('settings.t1S30SExponential'), '[reconnect]'],
  ]
  return (
    <div className="space-y-1.5 text-sm">
      <p className="font-medium">{t('settings.cameraConnectionDelays')}</p>
      {rows.map(([label, value, key]) => (
        <div key={key} className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <span>{label}</span>
          <span className="text-muted">{value}</span>
          <ConfigKey name={key} />
        </div>
      ))}
      <p className="text-xs text-muted">{FILE_NOTE}</p>
    </div>
  )
}

function Section({ category }: { category: Category }) {
  const { capabilities } = useData()
  const writable = useCapability('settings_write') === true
  const demo = useIsDemo()
  const readOnly = useReadOnly()
  const serverSettings = writable && !demo && readOnly === null
  const system = useLive((s) => s.system)
  const cameras = useLive((s) => s.cameras)
  const cap = (k: keyof NonNullable<typeof capabilities>) => (capabilities ? Boolean(capabilities[k]) : null)
  const yes = (v: boolean | null | undefined): ReactNode => (v == null ? '—' : v ? t('settings.yes') : t('settings.no'))

  switch (category) {
    case 'general':
      return (
        <SettingsSection title={t('settings.general')} description={t('settings.preferencesOfThisInterfaceSaved')}>
          <SettingRow label={t('settings.layout')} help={t('settings.layoutHelp')}>
            <DesktopSetting />
          </SettingRow>
          <SettingRow label={t('settings.theme')} help={t('settings.keptByThisBrowserSystem')}>
            <ThemeSetting />
          </SettingRow>
          <SettingRow label={t('settings.color')} help={t('settings.buttonsSelectionAndLinksKept')}>
            <AccentSetting />
          </SettingRow>
          <SettingRow label={t('settings.language')} help={t('settings.keptByThisBrowserThe')}>
            <LanguageSetting />
          </SettingRow>
          {serverSettings && (
            <SettingRow label={t('settings.serverLanguage')} help={t('settings.serverLanguageHelp')}>
              <ServerLanguageSetting />
            </SettingRow>
          )}
          <SettingRow label={t('settings.homePage')} help={t('settings.pageThisBrowserOpensAt')}>
            <HomePageSetting />
          </SettingRow>
        </SettingsSection>
      )
    case 'recording':
      return (
        <SettingsSection title={t('settings.recording')} description={t('settings.noReEncodingInFragmented')} available={cap('recordings')}>
          <GeneralSettingsForm section="recording" advancedExtra={{ count: 1, node: <CameraDelays /> }} />
        </SettingsSection>
      )
    case 'motion':
      return (
        <SettingsSection
          title={t('common.motionDetection')}
          description={t('settings.lightEngineWithoutAIFFmpeg')}
          available={cap('motion_detection')}
        >
          <SettingRow label={t('settings.camerasWithDetection')}>
            {formatNumber(cameras.filter((c) => c.motion.enabled).length)} / {formatNumber(cameras.length)}
          </SettingRow>
          <SettingRow label={t('settings.motionNow')}>
            {cameras.filter((c) => c.motion.active).map((c) => c.name).join(', ') || 'aucun'}
          </SettingRow>
          <GeneralSettingsForm section="motion" />
        </SettingsSection>
      )
    case 'sounds':
      return (
        <SettingsSection title={t('settings.soundsTitle')} description={t('settings.soundsDescription')} available={demo ? false : cap('talk')}>
          {cap('talk') && !demo ? (
            <SoundsSettings />
          ) : (
            <p className="px-5 py-4 text-sm text-muted">{t('settings.soundsUnavailable')}</p>
          )}
        </SettingsSection>
      )
    case 'journeys':
      return (
        <SettingsSection
          title={t('settings.journeysBetweenCameras')}
          description={t('settings.tellWhichCameraMayFollow')}
          available={cap('journeys')}
        >
          <JourneySettingsForm />
        </SettingsSection>
      )
    case 'ai':
      return <AiSection cap={cap} />
    case 'storage':
      return (
        <SettingsSection
          title={t('common.storage')}
          description={t('settings.storageDestinationsLocalDiskMounted')}
          available={cap('retention')}
        >
          <StorageSettings />
          <GeneralSettingsForm section="storage" />
        </SettingsSection>
      )
    case 'mqtt':
      return (
        <SettingsSection
          title="MQTT / Home Assistant"
          description={t('settings.publishesTheStateOfThe')}
          available={cap('mqtt')}
        >
          <MqttSettings />
        </SettingsSection>
      )
    case 'live':
      return (
        <SettingsSection title={t('settings.liveVideo')} description={t('settings.liveVideoDescription')}>
          <GeneralSettingsForm section="live" />
        </SettingsSection>
      )
    case 'restream':
      return (
        <SettingsSection title={t('settings.rtspRepublication')} description={t('settings.rtspRepublicationDescription')}>
          <RestreamSettings />
        </SettingsSection>
      )
    case 'https':
      return (
        <SettingsSection title={t('settings.accessAndHttps')} description={FILE_NOTE}>
          <SettingRow label={t('settings.interfaceAddress')} help={<ConfigKey name="web.listen" />}>
            <code>{window.location.host}</code>
          </SettingRow>
          <SettingRow label={t('common.signIn')} help={<>{t('settings.builtInHTTPS')}<ConfigKey name="web.tls_self_signed" />{t('settings.or')}<ConfigKey name="web.tls_cert" /> + <ConfigKey name="web.tls_key" />{t('settings.restartRequired')}</>}>
            {window.location.protocol === 'https:' ? 'HTTPS' : t('settings.hTTPNotEncrypted')}
          </SettingRow>
        </SettingsSection>
      )
    case 'webhooks':
      return (
        <SettingsSection title={t('settings.webhooks')} description={t('settings.addressesCalledOnEachEvent')} available={cap('settings_write')}>
          <WebhooksSettings />
        </SettingsSection>
      )
    case 'backup':
      return (
        <SettingsSection title={t('settings.configurationBackup')} description={t('settings.beforeReinstallingOrMovingTo')} available={cap('backup')}>
          <BackupSettings />
        </SettingsSection>
      )
    case 'audit':
      return (
        <SettingsSection title={t('settings.accountActivity')} description={t('settings.whoSignedInFromWhich')} available={cap('audit')}>
          <AuditLog />
        </SettingsSection>
      )
    case 'usage':
      return (
        <SettingsSection title={t('settings.statistics')} description={t('settings.whatRustNVRAndEachCamera')} available={cap('usage')}>
          <UsageStats />
        </SettingsSection>
      )
    case 'logs':
      return (
        <SettingsSection title={t('settings.logs')} description={t('settings.latestMessagesOfRustNVRUpdated')}>
          <LogsViewer />
        </SettingsSection>
      )
    case 'users':
      return (
        <SettingsSection
          title={t('settings.users')}
          description={t('settings.interfaceAccountsAdministratorsEverythingAnd')}
          available={cap('users')}
        >
          <UsersSettings />
        </SettingsSection>
      )
    case 'system':
      return (
        <SettingsSection title={t('settings.system')}>
          <SettingRow label={t('settings.version')}>{system?.version ?? '—'}</SettingRow>
          <SettingRow label={t('settings.runningFor')}>{system ? formatDuration(system.uptime_seconds * 1000) : '—'}</SettingRow>
          <SettingRow label={t('settings.rustNVRMemoryWithFFmpeg')} help={scopeHelp(system?.service_scope)}>
            {system?.service_memory_bytes == null
              ? '—'
              : system.service_memory_limit_bytes
                ? t('settings.serviceMemoryBytesOutOf', { service_memory_bytes: formatBytes(system.service_memory_bytes), service_memory_limit_bytes: formatBytes(system.service_memory_limit_bytes) })
                : formatBytes(system.service_memory_bytes)}
          </SettingRow>
          <SettingRow label={t('settings.rustNVRCPUWithFFmpeg')} help={t('settings.asAPercentageOfOne')}>
            {system?.service_cpu_percent == null ? '—' : `${formatNumber(system.service_cpu_percent, 1)} %`}
          </SettingRow>
          <SettingRow label={t('settings.rustNVRProgramAlone')} help={t('settings.withoutTheFFmpegProcessesIt')}>
            {`${formatBytes(system?.process_rss_bytes)} · ${system?.process_cpu_percent == null ? '—' : `${formatNumber(system.process_cpu_percent, 1)} %`}`}
          </SettingRow>
          <SettingRow label={t('settings.machine')} help={t('settings.theWholeMachineUnderDocker')}>
            {`CPU ${formatPercent(system?.cpu_percent)} · RAM ${formatBytes(system?.memory_used_bytes)} / ${formatBytes(system?.memory_total_bytes)}`}
          </SettingRow>
          <SettingRow label={t('settings.liveVideoAvailable')}>{yes(cap('live_video'))}</SettingRow>
          <SettingRow label={t('settings.restartOrStop')} help={t('settings.closesTheRecordingsBeingWritten')}>
            <PowerControls />
          </SettingRow>
        </SettingsSection>
      )
  }
}

/** What the « with FFmpeg » figures cover, for the help text. */
function scopeHelp(scope: SystemInfo['service_scope']): string {
  switch (scope) {
    case 'container':
      return t('settings.theWholeContainerSameFigure')
    case 'service':
      return t('settings.theWholeSystemdServiceRustNVR')
    case 'processes':
      return t('settings.rustNVRAndTheFFmpegProcesses')
    default:
      return t('settings.measuredOnLinuxOnly')
  }
}

type AiTab = 'recognition' | 'mcp'

/** Paramètres → Intelligence artificielle: object recognition, and the MCP server (`?tab=mcp`). */
function AiSection({ cap }: { cap: (key: keyof Capabilities) => boolean | null }) {
  const query = useLocation().query
  const tab: AiTab = query.get('tab') === 'mcp' ? 'mcp' : 'recognition'
  const choose = (next: AiTab) => {
    const q = new URLSearchParams(query)
    q.set('section', 'ai')
    if (next === 'mcp') q.set('tab', 'mcp')
    else q.delete('tab')
    navigate(`/settings?${q.toString()}`, { replace: true })
  }
  return (
    <div className="space-y-3">
      <Tabs
        tabs={[
          { key: 'recognition' as const, label: t('settings.aiTabRecognition') },
          { key: 'mcp' as const, label: t('settings.aiTabMcp') },
        ]}
        active={tab}
        onChange={choose}
      />
      {tab === 'recognition' ? (
        <SettingsSection
          title={t('settings.artificialIntelligence')}
          description={t('settings.optionalRecognizesObjectsPeopleVehicles')}
          available={cap('settings_write')}
        >
          <AiSettings />
        </SettingsSection>
      ) : (
        <SettingsSection title={t('settings.mcpServer')} description={t('settings.mcpServerDescription')} available={cap('mcp_available') === false ? false : cap('mcp')}>
          <McpSettings />
        </SettingsSection>
      )}
    </div>
  )
}

export function SettingsPage() {
  const requested = useLocation().query.get('section')
  const groups = useIsViewer() ? VIEWER_GROUPS : GROUPS
  const keys = groups.flatMap((g) => g.items.map((i) => i.key))
  const known = (name: string | null): Category | undefined => {
    const key = name ? (MOVED[name] ?? name) : undefined
    return keys.find((k) => k === key)
  }
  const [chosen, setCategory] = useState<Category>(known(requested) ?? 'general')
  // A link to another category while this page is open (`?section=`).
  useEffect(() => {
    const asked = known(requested)
    if (asked) setCategory(asked)
  }, [requested, groups])
  // A category of the administrators (a link, or the role changed since): the interface one.
  const category = keys.includes(chosen) ? chosen : 'general'
  const group = groups.find((g) => g.items.some((i) => i.key === category))
  return (
    <>
      <PageHeader title={t('settings.settings')} />
      <div className="grid gap-4 lg:grid-cols-[240px_minmax(0,1fr)]">
        <GroupedNav groups={groups} current={category} onPick={(next) => leave(() => setCategory(next))} label={t('settings.settingsCategories')} storageKey="rustnvr.settingsClosedGroups" />
        <div className="min-w-0 space-y-2">
          {group && <p className="hidden text-xs text-muted lg:block">{group.title} › {group.items.find((i) => i.key === category)?.label}</p>}
          <Section category={category} />
        </div>
      </div>
    </>
  )
}
