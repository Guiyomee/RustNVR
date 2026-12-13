import { useEffect, useState, type ReactNode } from 'react'
import { ConfigKey, SettingRow, SettingsSection } from '../components/settings/SettingsSection'
import { AiSettings } from '../components/settings/AiSettings'
import { AuditLog } from '../components/settings/AuditLog'
import { useIsViewer } from '../auth/AuthGate'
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
import { PageHeader } from '../components/ui/Card'
import { useData, useLive } from '../data/DataContext'
import { formatBytes, formatDuration, formatNumber, formatPercent } from '../lib/format'
import type { Capabilities, SystemInfo } from '../types/api'
import { navigate, useLocation } from '../lib/router'
import { useTheme } from '../lib/theme'
import { ACCENT_PRESETS, accentColors, useAccent } from '../lib/accent'
import { HOME_PAGES, useHomePage } from '../lib/home'
import { Segmented, Tabs } from '../components/ui/Tabs'
import { lang, languageChoices, setLang, t, type LanguageChoice } from '../lib/i18n'

type Category =
  | 'backup'
  | 'webhooks'
  | 'general'
  | 'cameras'
  | 'recording'
  | 'motion'
  | 'journeys'
  | 'ai'
  | 'storage'
  | 'mqtt'
  | 'network'
  | 'users'
  | 'audit'
  | 'logs'
  | 'usage'
  | 'system'

const CATEGORIES: { key: Category; label: string }[] = [
  { key: 'general', label: t('settings.general') },
  { key: 'cameras', label: t('common.cameras') },
  { key: 'recording', label: t('settings.recording') },
  { key: 'motion', label: t('common.motionDetection') },
  { key: 'journeys', label: t('settings.journeys') },
  { key: 'ai', label: t('settings.artificialIntelligence') },
  { key: 'storage', label: t('common.storage') },
  { key: 'mqtt', label: 'MQTT / Home Assistant' },
  { key: 'webhooks', label: t('settings.webhooks') },
  { key: 'backup', label: t('settings.backup') },
  { key: 'network', label: t('settings.network') },
  { key: 'users', label: t('settings.users') },
  { key: 'audit', label: t('settings.accountActivity') },
  { key: 'logs', label: t('settings.logs') },
  { key: 'usage', label: t('settings.statistics') },
  { key: 'system', label: t('settings.system') },
]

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
const VIEWER_CATEGORIES: { key: Category; label: string }[] = [
  { key: 'general', label: t('settings.general') },
  { key: 'users', label: t('settings.myAccount') },
]

const FILE_NOTE = t('settings.theseSettingsAreChangedIn')

function Section({ category }: { category: Category }) {
  const { capabilities } = useData()
  const system = useLive((s) => s.system)
  const cameras = useLive((s) => s.cameras)
  const cap = (k: keyof NonNullable<typeof capabilities>) => (capabilities ? Boolean(capabilities[k]) : null)
  const yes = (v: boolean | null | undefined): ReactNode => (v == null ? '—' : v ? t('settings.yes') : t('settings.no'))

  switch (category) {
    case 'general':
      return (
        <SettingsSection title={t('settings.general')} description={t('settings.preferencesOfThisInterfaceSaved')}>
          <SettingRow label={t('settings.theme')} help={t('settings.keptByThisBrowserSystem')}>
            <ThemeSetting />
          </SettingRow>
          <SettingRow label={t('settings.color')} help={t('settings.buttonsSelectionAndLinksKept')}>
            <AccentSetting />
          </SettingRow>
          <SettingRow label={t('settings.language')} help={t('settings.keptByThisBrowserThe')}>
            <LanguageSetting />
          </SettingRow>
          <SettingRow label={t('settings.homePage')} help={t('settings.pageThisBrowserOpensAt')}>
            <HomePageSetting />
          </SettingRow>
        </SettingsSection>
      )
    case 'cameras':
      return (
        <SettingsSection title={t('common.cameras')} description={FILE_NOTE} available={cap('camera_management')}>
          <SettingRow label={t('settings.configuredCameras')} help={<ConfigKey name="[[cameras]]" />}>
            {formatNumber(cameras.length)}
          </SettingRow>
          <SettingRow label={t('settings.connectionTimeout')} help={<ConfigKey name="main.connect_timeout_seconds" />} advanced>
            {t('settings.t10SByDefault')}
          </SettingRow>
          <SettingRow label={t('settings.stalledStreamDetection')} help={<ConfigKey name="main.stall_timeout_seconds" />} advanced>
            {t('settings.t10SByDefault')}
          </SettingRow>
          <SettingRow label={t('settings.reconnection')} help={<ConfigKey name="[reconnect]" />} advanced>
            {t('settings.t1S30SExponential')}
          </SettingRow>
        </SettingsSection>
      )
    case 'recording':
      return (
        <SettingsSection title={t('settings.recording')} description={t('settings.noReEncodingInFragmented')} available={cap('recordings')}>
          <GeneralSettingsForm section="recording" />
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
    case 'network':
      return (
        <SettingsSection title={t('settings.network')} description={FILE_NOTE}>
          <SettingRow label={t('settings.interfaceAddress')} help={<ConfigKey name="web.listen" />}>
            <code>{window.location.host}</code>
          </SettingRow>
          <SettingRow label={t('common.signIn')} help={<>{t('settings.builtInHTTPS')}<ConfigKey name="web.tls_self_signed" />{t('settings.or')}<ConfigKey name="web.tls_cert" /> + <ConfigKey name="web.tls_key" />{t('settings.restartRequired')}</>}>
            {window.location.protocol === 'https:' ? 'HTTPS' : t('settings.hTTPNotEncrypted')}
          </SettingRow>
          <GeneralSettingsForm section="live" />
          <RestreamSettings />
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
  const categories = useIsViewer() ? VIEWER_CATEGORIES : CATEGORIES
  const [chosen, setCategory] = useState<Category>(categories.find((c) => c.key === requested)?.key ?? 'general')
  // A link to another category while this page is open (`?section=`).
  useEffect(() => {
    const asked = categories.find((c) => c.key === requested)?.key
    if (asked) setCategory(asked)
  }, [requested, categories])
  // A category of the administrators (a link, or the role changed since): the first one.
  const category = categories.some((c) => c.key === chosen) ? chosen : 'general'
  return (
    <>
      <PageHeader title={t('settings.settings')} />
      <div className="grid gap-4 lg:grid-cols-[220px_minmax(0,1fr)]">
        <nav aria-label={t('settings.settingsCategories')} className="flex gap-1 overflow-x-auto lg:flex-col">
          {categories.map((c) => (
            <button
              key={c.key}
              type="button"
              onClick={() => setCategory(c.key)}
              aria-current={c.key === category ? 'true' : undefined}
              className={`shrink-0 rounded-md px-3 py-2 text-left text-sm ${c.key === category ? 'bg-card text-fg' : 'text-muted hover:text-fg'}`}
            >
              {c.label}
            </button>
          ))}
        </nav>
        <Section category={category} />
      </div>
    </>
  )
}
