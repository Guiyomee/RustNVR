import { CircleArrowUp, CirclePause, FlaskConical, RefreshCw, ShieldAlert, X } from 'lucide-react'
import { useState, type ReactNode } from 'react'
import { describeError } from '../../api/client'
import { setDetectionPaused } from '../../api/endpoints'
import { useReadOnly } from '../../auth/AuthGate'
import { useData, useLive } from '../../data/DataContext'
import { useStoredFlag } from '../../hooks/useUi'
import { Link } from '../../lib/router'
import { MobileNav } from './MobileNav'
import { Sidebar } from './Sidebar'
import { Topbar } from './Topbar'
import { WhatsNewProvider } from '../whatsnew/WhatsNew'
import { t } from '../../lib/i18n'
import { UnsavedDialog } from '../ui/Unsaved'
import { Toaster } from '../ui/Toaster'

function DemoBanner() {
  return (
    <div role="status" className="flex flex-wrap items-center justify-center gap-x-3 gap-y-1 bg-warn px-4 py-1.5 text-center text-xs font-semibold text-bg-2">
      <FlaskConical className="size-4" aria-hidden />
      {t('appLayout.dEMOFictionalCamerasPicturesAnd')}
      <a className="underline underline-offset-2" href="https://github.com/Guiyomee/RustNVR" target="_blank" rel="noreferrer">
        {t('appLayout.installRustNVR')}
      </a>
    </div>
  )
}

function NoAuthBanner() {
  const auth = useLive((s) => s.system?.auth_enabled)
  if (auth !== false) return null
  return (
    <div role="alert" className="flex items-center justify-center gap-2 border-b border-warn/40 bg-warn/10 px-4 py-1.5 text-center text-xs text-warn">
      <ShieldAlert className="size-4 shrink-0" aria-hidden />
      {t('appLayout.interfaceReachableWithoutAuthenticationSet')}
    </div>
  )
}

/** Motion detection paused on every camera (Home Assistant « Détection » switch). */
function PausedBanner() {
  const paused = useLive((s) => s.cameras.some((c) => c.motion.paused))
  const readOnly = useReadOnly()
  const { source } = useData()
  const [busy, setBusy] = useState(false)
  if (!paused) return null
  const resume = async () => {
    setBusy(true)
    try {
      await setDetectionPaused(false)
    } catch (e) {
      source.store.notify('error', describeError(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div role="status" className="flex flex-wrap items-center justify-center gap-x-3 gap-y-1 border-b border-warn/40 bg-warn/10 px-4 py-1.5 text-center text-xs text-warn">
      <CirclePause className="size-4 shrink-0" aria-hidden />
      {t('appLayout.motionDetectionPausedOnEvery')}
      {readOnly ? (
        <span>{t('appLayout.anAdministratorCanResumeIt')}</span>
      ) : (
        <button type="button" className="rounded border border-warn/60 px-2 py-0.5 font-medium hover:bg-warn/20" onClick={() => void resume()}>
          {busy ? t('appLayout.resuming') : t('common.resume')}
        </button>
      )}
    </div>
  )
}

/** An update was installed while the server runs: the interface may already be the new one. */
function RestartBanner() {
  const needed = useLive((s) => s.system?.restart_needed)
  const restored = useLive((s) => s.system?.config_restored)
  if (restored && !needed) {
    return (
      <div role="alert" className="flex flex-wrap items-center justify-center gap-x-2 gap-y-1 border-b border-accent/40 bg-accent/10 px-4 py-1.5 text-center text-xs text-accent">
        <RefreshCw className="size-4 shrink-0" aria-hidden />
        {t('appLayout.configurationRestoredRestartRustNVRTo')}
        <code className="font-mono">docker restart rustnvr</code>{t('appLayout.or')}<code className="font-mono">systemctl restart rustnvr</code>
        {t('appLayout.untilThenRustNVRKeepsThe')}
      </div>
    )
  }
  if (!needed) return null
  return (
    <div role="alert" className="flex flex-wrap items-center justify-center gap-x-2 gap-y-1 border-b border-accent/40 bg-accent/10 px-4 py-1.5 text-center text-xs text-accent">
      <RefreshCw className="size-4 shrink-0" aria-hidden />
      {t('appLayout.aNewVersionOfRustNVR')}
      <code className="font-mono">rustnvr run -c config.toml</code>{t('appLayout.or')}<code className="font-mono">systemctl restart rustnvr</code>{t('appLayout.untilThenSomeFunctionsOf')}
    </div>
  )
}

const DISMISSED_UPDATE_KEY = 'rustnvr.update.dismissed'

/** A newer version is published: once per version, until closed. */
function UpdateBanner() {
  const version = useLive((s) => s.system?.update_available ?? null)
  const [dismissed, setDismissed] = useState(() => window.localStorage.getItem(DISMISSED_UPDATE_KEY))
  if (!version || dismissed === version) return null
  return (
    <div role="status" className="flex flex-wrap items-center justify-center gap-x-3 gap-y-1 border-b border-warn/40 bg-warn/10 px-4 py-1.5 text-center text-xs text-warn">
      <CircleArrowUp className="size-4 shrink-0" aria-hidden />
      RustNVR {version}{t('appLayout.isAvailable')}
      <Link to="/about" className="font-medium underline">
        {t('appLayout.seeWhatsNewAndHow')}
      </Link>
      <button
        type="button"
        aria-label={t('appLayout.hideUntilTheNextVersion')}
        title={t('appLayout.hideUntilTheNextVersion')}
        className="rounded p-0.5 hover:bg-warn/20"
        onClick={() => {
          window.localStorage.setItem(DISMISSED_UPDATE_KEY, version)
          setDismissed(version)
        }}
      >
        <X className="size-3.5" aria-hidden />
      </button>
    </div>
  )
}

function BackupBanner() {
  const problems = useLive((s) => s.system?.backup_problems)
  if (!problems?.length) return null
  return (
    <div role="alert" className="flex flex-wrap items-center justify-center gap-x-2 gap-y-1 border-b border-err/40 bg-err/10 px-4 py-1.5 text-center text-xs text-err">
      <ShieldAlert className="size-4 shrink-0" aria-hidden />
      {t('appLayout.backupProblem')} {problems.map((p) => p.name).join(', ')}
      <Link to="/backup" className="font-medium underline">
        {t('appLayout.backupProblemLink')}
      </Link>
    </div>
  )
}

/** What everyone must know, over every page (and on the desktop). */
export function Banners() {
  const { mode } = useData()
  return mode === 'demo' ? (
    <DemoBanner />
  ) : (
    <>
      <RestartBanner />
      <BackupBanner />
      <UpdateBanner />
      <PausedBanner />
      <NoAuthBanner />
    </>
  )
}

export function AppLayout({ children }: { children: ReactNode }) {
  const { mode } = useData()
  const [collapsed, setCollapsed] = useStoredFlag('rustnvr.sidebar.collapsed', true)
  const [mobileOpen, setMobileOpen] = useState(false)
  const layout = (
    <div className="flex min-h-screen">
      <Sidebar collapsed={collapsed} onToggleCollapsed={() => setCollapsed(!collapsed)} mobileOpen={mobileOpen} onCloseMobile={() => setMobileOpen(false)} />
      <div className="flex min-w-0 flex-1 flex-col">
        <Banners />
        <Topbar />
        {/* Bottom room for the phone bar. */}
        <main className="mx-auto w-full max-w-[1920px] flex-1 p-4 pb-24 lg:p-6">{children}</main>
      </div>
      <MobileNav onMore={() => setMobileOpen(true)} />
      <Toaster />
      <UnsavedDialog />
    </div>
  )
  // The demo has no release to tell about.
  return mode === 'demo' ? layout : <WhatsNewProvider>{layout}</WhatsNewProvider>
}
