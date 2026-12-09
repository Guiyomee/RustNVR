import { useState, type ReactNode } from 'react'
import { ConfigKey, SettingRow, SettingsSection } from '../components/settings/SettingsSection'
import { AiSettings } from '../components/settings/AiSettings'
import { AuditLog } from '../components/settings/AuditLog'
import { useIsViewer } from '../auth/AuthGate'
import { BackupSettings } from '../components/settings/BackupSettings'
import { GeneralSettingsForm } from '../components/settings/GeneralSettingsForm'
import { JourneySettingsForm } from '../components/settings/JourneySettings'
import { RestreamSettings } from '../components/settings/RestreamSettings'
import { LogsViewer } from '../components/settings/LogsViewer'
import { MqttSettings } from '../components/settings/MqttSettings'
import { PowerControls } from '../components/settings/PowerControls'
import { StorageSettings } from '../components/settings/StorageSettings'
import { UsageStats } from '../components/settings/UsageStats'
import { UsersSettings } from '../components/settings/UsersSettings'
import { WebhooksSettings } from '../components/settings/WebhooksSettings'
import { PageHeader } from '../components/ui/Card'
import { useData, useLive } from '../data/DataContext'
import { formatBytes, formatDuration, formatNumber, formatPercent } from '../lib/format'
import type { SystemInfo } from '../types/api'
import { useLocation } from '../lib/router'
import { useTheme } from '../lib/theme'
import { ACCENT_PRESETS, accentColors, useAccent } from '../lib/accent'
import { HOME_PAGES, useHomePage } from '../lib/home'
import { Segmented } from '../components/ui/Tabs'
import { lang, setLang, t } from '../lib/i18n'

type Category =
    | 'backup'
| 'mqtt'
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
  { key: 'general', label: t('Général', 'General') },
  { key: 'cameras', label: t('Caméras', 'Cameras') },
  { key: 'recording', label: t('Enregistrement', 'Recording') },
  { key: 'motion', label: t('Détection de mouvement', 'Motion detection') },
  { key: 'journeys', label: t('Trajets', 'Journeys') },
  { key: 'ai', label: t('Intelligence artificielle', 'Artificial intelligence') },
  { key: 'storage', label: t('Stockage', 'Storage') },
  { key: 'mqtt', label: 'MQTT / Home Assistant' },
  { key: 'webhooks', label: t('Webhooks', 'Webhooks') },
  { key: 'backup', label: t('Sauvegarde', 'Backup') },
  { key: 'network', label: t('Réseau', 'Network') },
  { key: 'users', label: t('Utilisateurs', 'Users') },
  { key: 'audit', label: t('Activité des comptes', 'Account activity') },
  { key: 'logs', label: t('Journaux', 'Logs') },
  { key: 'usage', label: t('Statistiques', 'Statistics') },
  { key: 'system', label: t('Système', 'System') },
]

function ThemeSetting() {
  const [theme, setTheme] = useTheme()
  return (
    <Segmented
      label={t('Thème', 'Theme')}
      options={[
        { value: 'dark' as const, label: t('Sombre', 'Dark') },
        { value: 'light' as const, label: t('Clair', 'Light') },
        { value: 'system' as const, label: t('Système', 'System') },
      ]}
      value={theme}
      onChange={setTheme}
    />
  )
}

const PRESET_LABELS: Record<string, string> = {
  copper: t('Cuivre', 'Copper'),
  blue: t('Bleu', 'Blue'),
  teal: t('Turquoise', 'Teal'),
  green: t('Vert', 'Green'),
  violet: t('Violet', 'Violet'),
  rose: t('Rose', 'Pink'),
}

/** Accent color: a preset, or any color picked. */
function AccentSetting() {
  const [accent, setAccent] = useAccent()
  const custom = accent.startsWith('#')
  const light = document.documentElement.dataset.theme === 'light'
  return (
    <div className="flex flex-wrap items-center gap-2" role="radiogroup" aria-label={t('Couleur', 'Color')}>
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
        {t('Autre…', 'Other…')}
        <input
          type="color"
          aria-label={t('Choisir une couleur', 'Pick a color')}
          className="absolute inset-0 cursor-pointer opacity-0"
          value={custom ? accent : '#e08a4e'}
          onChange={(e) => setAccent(e.target.value.toLowerCase())}
        />
      </label>
    </div>
  )
}

function HomePageSetting() {
  const [home, setHome] = useHomePage()
  return (
    <select aria-label={t("Page d'accueil", 'Home page')} className="h-8 rounded-md border border-line bg-bg-2 px-2 text-sm" value={home} onChange={(e) => setHome(e.target.value)}>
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
  { key: 'general', label: t('Général', 'General') },
  { key: 'users', label: t('Mon compte', 'My account') },
]

const FILE_NOTE = t('Ces réglages se modifient dans config.toml (redémarrage requis).', 'These settings are changed in config.toml (restart required).')

function Section({ category }: { category: Category }) {
  const { capabilities } = useData()
  const system = useLive((s) => s.system)
  const cameras = useLive((s) => s.cameras)
  const cap = (k: keyof NonNullable<typeof capabilities>) => (capabilities ? Boolean(capabilities[k]) : null)
  const yes = (v: boolean | null | undefined): ReactNode => (v == null ? '—' : v ? t('Oui', 'Yes') : t('Non', 'No'))

  switch (category) {
    case 'general':
      return (
        <SettingsSection title={t('Général', 'General')} description={t('Préférences de cette interface, enregistrées dans le navigateur.', 'Preferences of this interface, saved in the browser.')}>
          <SettingRow label={t('Thème', 'Theme')} help={t('Retenu par ce navigateur. « Système » suit le réglage clair ou sombre de l’appareil.', 'Kept by this browser. « System » follows the light or dark setting of the device.')}>
            <ThemeSetting />
          </SettingRow>
          <SettingRow label={t('Couleur', 'Color')} help={t('Boutons, sélection et liens. Retenue par ce navigateur ; ajustée au thème pour rester lisible.', 'Buttons, selection and links. Kept by this browser; adjusted to the theme to stay readable.')}>
            <AccentSetting />
          </SettingRow>
          <SettingRow label={t('Langue', 'Language')} help={t('Retenue par ce navigateur ; la page se recharge. Les messages venant du serveur (erreurs, journal) restent en français.', 'Kept by this browser; the page reloads. Messages coming from the server (errors, log) stay in French.')}>
            <Segmented
              label={t('Langue', 'Language')}
              options={[
                { value: 'fr' as const, label: 'Français' },
                { value: 'en' as const, label: 'English' },
              ]}
              value={lang()}
              onChange={setLang}
            />
          </SettingRow>
          <SettingRow label={t("Page d'accueil", 'Home page')} help={t("Page ouverte par ce navigateur à l'adresse de RustNVR, par exemple le mur d'écrans pour un écran qui lui est réservé. Le menu « Vue d'ensemble » y mène toujours.", "Page this browser opens at RustNVR's address, for instance the video wall on a screen kept for it. The « Overview » menu still leads to the overview.")}>
            <HomePageSetting />
          </SettingRow>
        </SettingsSection>
      )
    case 'cameras':
      return (
        <SettingsSection title={t('Caméras', 'Cameras')} description={FILE_NOTE} available={cap('camera_management')}>
          <SettingRow label={t('Caméras configurées', 'Configured cameras')} help={<ConfigKey name="[[cameras]]" />}>
            {formatNumber(cameras.length)}
          </SettingRow>
          <SettingRow label={t('Délai de connexion', 'Connection timeout')} help={<ConfigKey name="main.connect_timeout_seconds" />} advanced>
            {t('10 s par défaut', '10 s by default')}
          </SettingRow>
          <SettingRow label={t('Détection de flux bloqué', 'Stalled stream detection')} help={<ConfigKey name="main.stall_timeout_seconds" />} advanced>
            {t('10 s par défaut', '10 s by default')}
          </SettingRow>
          <SettingRow label={t('Reconnexion', 'Reconnection')} help={<ConfigKey name="[reconnect]" />} advanced>
            {t('1 s → 30 s, exponentielle', '1 s → 30 s, exponential')}
          </SettingRow>
        </SettingsSection>
      )
    case 'recording':
      return (
        <SettingsSection title={t('Enregistrement', 'Recording')} description={t('Sans réencodage, en MP4 fragmenté. Le mode (continu ou sur mouvement) se choisit dans la fiche de chaque caméra.', 'No re-encoding, in fragmented MP4. The mode (continuous or on motion) is chosen in the settings of each camera.')} available={cap('recordings')}>
          <GeneralSettingsForm section="recording" />
        </SettingsSection>
      )
    case 'motion':
      return (
        <SettingsSection
          title={t('Détection de mouvement', 'Motion detection')}
          description={t("Moteur léger sans IA : FFmpeg décode le sous-flux en petites images grises, comparées à un fond qui s'adapte lentement. Elle s'active caméra par caméra (onglet Détection de chaque caméra).", "Light engine without AI: FFmpeg decodes the sub stream into small grey pictures, compared with a slowly adapting background. It is turned on camera by camera (Detection tab of each camera).")}
          available={cap('motion_detection')}
        >
          <SettingRow label={t('Caméras avec détection', 'Cameras with detection')}>
            {formatNumber(cameras.filter((c) => c.motion.enabled).length)} / {formatNumber(cameras.length)}
          </SettingRow>
          <SettingRow label={t('Mouvement en cours', 'Motion now')}>
            {cameras.filter((c) => c.motion.active).map((c) => c.name).join(', ') || 'aucun'}
          </SettingRow>
          <GeneralSettingsForm section="motion" />
        </SettingsSection>
      )
    case 'journeys':
      return (
        <SettingsSection
          title={t('Trajets entre caméras', 'Journeys between cameras')}
          description={t("Indiquez quelle caméra peut suivre quelle autre (« Sonnette → Entrée »). Quand l'IA reconnaît le même objet sur une caméra puis sur la suivante dans le délai, les deux événements forment un seul trajet, affiché d'un bloc dans Événements et relu caméras côte à côte. Il faut l'IA : sans objet reconnu, pas de trajet.", "Tell which camera may follow which other (« Doorbell → Entrance »). When the AI recognizes the same object on a camera then on the next one within the delay, both events make one journey, shown as one block in Events and played back cameras side by side. It needs the AI: no recognized object, no journey.")}
          available={cap('journeys')}
        >
          <JourneySettingsForm />
        </SettingsSection>
      )
    case 'ai':
      return (
        <SettingsSection
          title={t('Intelligence artificielle', 'Artificial intelligence')}
          description={t("Optionnelle : reconnaît les objets (personnes, véhicules, animaux…) sur les images des mouvements détectés. Aucun modèle n'est fourni ; RustNVR fonctionne entièrement sans IA.", "Optional: recognizes objects (people, vehicles, animals…) in the pictures of detected motion. No model is shipped; RustNVR works fully without AI.")}
          available={cap('settings_write')}
        >
          <AiSettings />
        </SettingsSection>
      )
    case 'storage':
      return (
        <SettingsSection
          title={t('Stockage', 'Storage')}
          description={t("Points de stockage (disque local, partages NAS montés, S3, SFTP) et rétention des vidéos. Les modifications s'appliquent immédiatement, sans redémarrage.", "Storage destinations (local disk, mounted NAS shares, S3, SFTP) and video retention. Changes apply at once, without restart.")}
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
          description={t("Publie l'état des caméras, les mouvements et leurs images, avec découverte automatique dans Home Assistant. Appliqué immédiatement.", "Publishes the state of the cameras, motion and its pictures, with automatic discovery in Home Assistant. Applied at once.")}
          available={cap('mqtt')}
        >
          <MqttSettings />
        </SettingsSection>
      )
    case 'network':
      return (
        <SettingsSection title={t('Réseau', 'Network')} description={FILE_NOTE}>
          <SettingRow label={t("Adresse de l'interface", "Interface address")} help={<ConfigKey name="web.listen" />}>
            <code>{window.location.host}</code>
          </SettingRow>
          <SettingRow label={t('Connexion', 'Sign in')} help={<>{t('HTTPS intégré : ', 'Built-in HTTPS: ')}<ConfigKey name="web.tls_self_signed" />{t(' ou ', ' or ')}<ConfigKey name="web.tls_cert" /> + <ConfigKey name="web.tls_key" />{t(' (redémarrage requis).', ' (restart required).')}</>}>
            {window.location.protocol === 'https:' ? 'HTTPS' : t('HTTP (non chiffré)', 'HTTP (not encrypted)')}
          </SettingRow>
          <GeneralSettingsForm section="live" />
          <RestreamSettings />
        </SettingsSection>
      )
    case 'webhooks':
      return (
        <SettingsSection title={t('Webhooks', 'Webhooks')} description={t('Adresses appelées à chaque événement (mouvement, objets reconnus, fin), avec le JSON de l’événement et son image : n8n, Node-RED, Home Assistant, script… sans MQTT. Appliqués tout de suite.', 'Addresses called on each event (motion, recognized objects, end), with the JSON of the event and its picture: n8n, Node-RED, Home Assistant, script… without MQTT. Applied at once.')} available={cap('settings_write')}>
          <WebhooksSettings />
        </SettingsSection>
      )
    case 'backup':
      return (
        <SettingsSection title={t('Sauvegarde de la configuration', 'Configuration backup')} description={t('Avant une réinstallation ou un changement de machine : un fichier chiffré par une phrase secrète, à restaurer ici ensuite. La restauration prend effet au redémarrage de RustNVR.', 'Before reinstalling or moving to another machine: a file encrypted with a passphrase, to restore here afterwards. A restore takes effect when RustNVR restarts.')} available={cap('backup')}>
          <BackupSettings />
        </SettingsSection>
      )
    case 'audit':
      return (
        <SettingsSection title={t('Activité des comptes', 'Account activity')} description={t('Qui s’est connecté, depuis quelle adresse, et qui a modifié quoi.', 'Who signed in, from which address, and who changed what.')} available={cap('audit')}>
          <AuditLog />
        </SettingsSection>
      )
    case 'usage':
      return (
        <SettingsSection title={t('Statistiques', 'Statistics')} description={t('Ce que consomment RustNVR et chaque caméra au fil du temps : processeur, mémoire, puce graphique, débit et reconnaissance d’objets, avec les pics.', 'What RustNVR and each camera use over time: processor, memory, graphics chip, bit rate and object recognition, with the peaks.')} available={cap('usage')}>
          <UsageStats />
        </SettingsSection>
      )
    case 'logs':
      return (
        <SettingsSection title={t('Journaux', 'Logs')} description={t('Derniers messages de RustNVR, mis à jour en direct : connexions des caméras, enregistrement, détection, erreurs.', 'Latest messages of RustNVR, updated live: camera connections, recording, detection, errors.')}>
          <LogsViewer />
        </SettingsSection>
      )
    case 'users':
      return (
        <SettingsSection
          title={t('Utilisateurs', 'Users')}
          description={t("Comptes de l'interface : administrateurs (tout) et lecteurs (consultation). Mots de passe chiffrés (Argon2), sessions de 30 jours, blocage après 5 essais manqués.", "Interface accounts: administrators (everything) and viewers (read only). Hashed passwords (Argon2), 30-day sessions, blocked after 5 failed attempts.")}
          available={cap('users')}
        >
          <UsersSettings />
        </SettingsSection>
      )
    case 'system':
      return (
        <SettingsSection title={t('Système', 'System')}>
          <SettingRow label={t('Version', 'Version')}>{system?.version ?? '—'}</SettingRow>
          <SettingRow label={t('Démarré depuis', 'Running for')}>{system ? formatDuration(system.uptime_seconds * 1000) : '—'}</SettingRow>
          <SettingRow label={t('Mémoire de RustNVR (avec FFmpeg)', 'RustNVR memory (with FFmpeg)')} help={scopeHelp(system?.service_scope)}>
            {system?.service_memory_bytes == null
              ? '—'
              : system.service_memory_limit_bytes
                ? t(`${formatBytes(system.service_memory_bytes)} sur ${formatBytes(system.service_memory_limit_bytes)} autorisés`, `${formatBytes(system.service_memory_bytes)} out of ${formatBytes(system.service_memory_limit_bytes)} allowed`)
                : formatBytes(system.service_memory_bytes)}
          </SettingRow>
          <SettingRow label={t('CPU de RustNVR (avec FFmpeg)', 'RustNVR CPU (with FFmpeg)')} help={t("En pourcentage d'un cœur, comme docker stats : 200 % = deux cœurs pleins.", 'As a percentage of one core, like docker stats: 200 % = two full cores.')}>
            {system?.service_cpu_percent == null ? '—' : `${formatNumber(system.service_cpu_percent, 1)} %`}
          </SettingRow>
          <SettingRow label={t('Programme RustNVR seul', 'RustNVR program alone')} help={t("Sans les FFmpeg qu'il lance : mémoire résidente et CPU en % d'un cœur.", 'Without the FFmpeg processes it starts: resident memory and CPU as % of one core.')}>
            {`${formatBytes(system?.process_rss_bytes)} · ${system?.process_cpu_percent == null ? '—' : `${formatNumber(system.process_cpu_percent, 1)} %`}`}
          </SettingRow>
          <SettingRow label={t('Machine', 'Machine')} help={t('Toute la machine (sous Docker : la machine hôte), CPU sur tous les cœurs ; affichée en haut de page.', 'The whole machine (under Docker: the host), CPU over all cores; shown at the top of the page.')}>
            {`CPU ${formatPercent(system?.cpu_percent)} · RAM ${formatBytes(system?.memory_used_bytes)} / ${formatBytes(system?.memory_total_bytes)}`}
          </SettingRow>
          <SettingRow label={t('Direct vidéo disponible', 'Live video available')}>{yes(cap('live_video'))}</SettingRow>
          <SettingRow label={t('Redémarrer ou arrêter', 'Restart or stop')} help={t('Termine proprement les enregistrements en cours. Redémarrer compte sur systemd ou Docker pour relancer RustNVR.', 'Closes the recordings being written cleanly. Restarting relies on systemd or Docker to start RustNVR again.')}>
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
      return t('Tout le conteneur : même calcul que docker stats (cache de fichiers actif compris).', 'The whole container: same figure as docker stats (active file cache included).')
    case 'service':
      return t('Tout le service systemd : RustNVR et les FFmpeg qu’il lance (cache de fichiers actif compris).', 'The whole systemd service: RustNVR and the FFmpeg processes it starts (active file cache included).')
    case 'processes':
      return t('RustNVR et les FFmpeg qu’il lance (somme des mémoires résidentes).', 'RustNVR and the FFmpeg processes it starts (resident memory added up).')
    default:
      return t('Mesure disponible sous Linux seulement.', 'Measured on Linux only.')
  }
}

export function SettingsPage() {
  const requested = useLocation().query.get('section')
  const categories = useIsViewer() ? VIEWER_CATEGORIES : CATEGORIES
  const [chosen, setCategory] = useState<Category>(categories.find((c) => c.key === requested)?.key ?? 'general')
  // A category of the administrators (a link, or the role changed since): the first one.
  const category = categories.some((c) => c.key === chosen) ? chosen : 'general'
  return (
    <>
      <PageHeader title={t('Paramètres', 'Settings')} />
      <div className="grid gap-4 lg:grid-cols-[220px_minmax(0,1fr)]">
        <nav aria-label={t('Catégories de paramètres', 'Settings categories')} className="flex gap-1 overflow-x-auto lg:flex-col">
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
