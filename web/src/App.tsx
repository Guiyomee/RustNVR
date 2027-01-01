import { Component, lazy, Suspense, useEffect, useState, type ComponentType, type ReactNode } from 'react'
import { AppLayout } from './components/layout/AppLayout'
import { Button } from './components/ui/Button'
import { Card } from './components/ui/Card'
import { EmptyState, LoadingState } from './components/ui/States'
import { AuthGate, useIsViewer } from './auth/AuthGate'
import { adminPage } from './components/layout/nav'
import { DataProvider } from './data/DataContext'
import { Link, matchPath, navigate, useLocation } from './lib/router'
import { ControlPage } from './pages/ControlPage'
import { t } from './lib/i18n'
import { DEMO_SITE } from './lib/build'
import { WindowPage } from './components/desktop/WindowPage'
import { IN_WINDOW, SPARE_PATH, useDesktop } from './lib/desktop'

const RELOADED_KEY = 'rustnvr.reloaded-for-update'

/** The pages loaded on demand, for the window prepared in advance. */
const loaders: (() => Promise<unknown>)[] = []

/**
 * A page loaded on demand. After an update of the interface the files of
 * an already open tab no longer exist: reload once to get the new ones
 * instead of showing a blank page.
 */
function lazyPage<P extends object>(load: () => Promise<ComponentType<P>>) {
  // Already loaded: shown without going through `lazy`, which waits a moment
  // (React holds back what follows a loading state).
  let loaded: ComponentType<P> | null = null
  loaders.push(() => load().then((component) => (loaded = component)))
  const Lazy = lazy(() =>
    load().then(
      (component) => {
        window.sessionStorage.removeItem(RELOADED_KEY)
        return { default: component }
      },
      (error: unknown) => {
        if (!window.sessionStorage.getItem(RELOADED_KEY)) {
          window.sessionStorage.setItem(RELOADED_KEY, '1')
          window.location.reload()
          return new Promise<never>(() => undefined)
        }
        throw error
      },
    ),
  ) as unknown as ComponentType<P>
  return function Page(props: P) {
    // Chosen once: changing it would start the page again.
    const [Chosen] = useState(() => loaded ?? Lazy)
    return <Chosen {...props} />
  }
}

/** Shows a way out instead of a blank page if a page fails to load or render. */
class PageBoundary extends Component<{ children: ReactNode; path: string }, { error: Error | null; path: string }> {
  state = { error: null as Error | null, path: this.props.path }
  static getDerivedStateFromError(error: Error) {
    return { error }
  }
  static getDerivedStateFromProps(props: { path: string }, state: { error: Error | null; path: string }) {
    // Navigating elsewhere clears the error.
    return props.path === state.path ? null : { error: null, path: props.path }
  }
  render() {
    if (!this.state.error) return this.props.children
    return (
      <Card>
        <EmptyState title={t('app.thisPageCouldNotBe')}>
          <span className="block">{this.state.error.message}</span>
          <span className="mt-3 block">
            <Button variant="primary" onClick={() => window.location.reload()}>
              {t('app.reload')}
            </Button>
          </span>
        </EmptyState>
      </Card>
    )
  }
}

// The dashboard is in the main bundle; other pages load on demand.
const CamerasPage = lazyPage(() => import('./pages/CamerasPage').then((m) => m.CamerasPage))
const CameraDetailPage = lazyPage(() => import('./pages/CameraDetailPage').then((m) => m.CameraDetailPage))
const EventsPage = lazyPage(() => import('./pages/EventsPage').then((m) => m.EventsPage))
const ImagesPage = lazyPage(() => import('./pages/ImagesPage').then((m) => m.ImagesPage))
const FacesPage = lazyPage(() => import('./pages/FacesPage').then((m) => m.FacesPage))
const VideosPage = lazyPage(() => import('./pages/VideosPage').then((m) => m.VideosPage))
const TimelapsesPage = lazyPage(() => import('./pages/TimelapsesPage').then((m) => m.TimelapsesPage))
const PlaybackPage = lazyPage(() => import('./pages/PlaybackPage').then((m) => m.PlaybackPage))
const StoragePage = lazyPage(() => import('./pages/StoragePage').then((m) => m.StoragePage))
const AiPage = lazyPage(() => import('./pages/AiPage').then((m) => m.AiPage))
const BackupPage = lazyPage(() => import('./pages/BackupPage').then((m) => m.BackupPage))
const SettingsPage = lazyPage(() => import('./pages/SettingsPage').then((m) => m.SettingsPage))
const AboutPage = lazyPage(() => import('./pages/AboutPage').then((m) => m.AboutPage))
const WallPage = lazyPage(() => import('./pages/WallPage').then((m) => m.WallPage))

const Desktop = lazyPage(() => import('./components/desktop/Desktop').then((m) => m.Desktop))

/** The wall of screens is shown alone (no menus); every other page in the layout, or in the windows of the desktop. */
function Shell({ mode }: { mode: string }) {
  const { path } = useLocation()
  const desktop = useDesktop()
  // The next window of the desktop: whatever page it is given shows at once.
  const spare = IN_WINDOW && path === SPARE_PATH
  useEffect(() => {
    if (spare) for (const load of loaders) load().catch(() => undefined)
  }, [spare])
  const alone = (page: ReactNode) => (
    <PageBoundary path={path} key={mode}>
      <Suspense fallback={<LoadingState />}>{page}</Suspense>
    </PageBoundary>
  )
  if (IN_WINDOW) return <WindowPage key={mode}>{path === '/mur' ? alone(<WallPage />) : <Routes />}</WindowPage>
  if (path === '/mur') return alone(<WallPage />)
  if (desktop) return alone(<Desktop />)
  return (
    <AppLayout key={mode}>
      <Routes />
    </AppLayout>
  )
}

function Routes() {
  const { path, query } = useLocation()
  const viewer = useIsViewer()
  let page: ReactNode
  // Paramètres → IA became its own menu: old links still land there.
  const oldAi = path === '/settings' && query.get('section') === 'ai'
  const ai = path === '/ai' || oldAi
  const aiTarget = query.get('tab') === 'mcp' ? '/ai?tab=mcp' : '/ai'
  // Paramètres → Sauvegarde too.
  const oldBackup = path === '/settings' && query.get('section') === 'backup'
  const backup = path === '/backup' || oldBackup
  // And Paramètres → Stockage, now part of the storage page.
  const oldStorage = path === '/settings' && query.get('section') === 'storage'
  // The address becomes /ai, /backup or /storage (menu, window of the desktop), in place of the old one.
  useEffect(() => {
    if (oldAi) navigate(aiTarget, { replace: true })
    else if (oldBackup) navigate('/backup', { replace: true })
    else if (oldStorage) navigate('/storage', { replace: true })
  }, [oldAi, aiTarget, oldBackup, oldStorage])
  const detail = matchPath('/cameras/:id', path)
  if (viewer && adminPage(ai ? '/ai' : backup ? '/backup' : oldStorage ? '/storage' : path))
    page = (
      <Card>
        <EmptyState title={t('app.pageForAdministratorsOnly')}>
          <Link to="/" className="text-accent hover:underline">
            {t('app.backToTheOverview')}
          </Link>
        </EmptyState>
      </Card>
    )
  else if (path === '/') page = <ControlPage />
  else if (path === '/cameras') page = <CamerasPage />
  else if (detail) page = <CameraDetailPage key={detail.id} id={detail.id ?? ''} />
  else if (path === '/events') page = <EventsPage />
  else if (path === '/images') page = <ImagesPage />
  else if (path === '/visages') page = <FacesPage />
  else if (path === '/videos') page = <VideosPage />
  else if (path === '/timelapses') page = <TimelapsesPage />
  else if (path === '/playback') page = <PlaybackPage />
  else if (path === '/storage' || oldStorage) page = <StoragePage />
  else if (ai) page = <AiPage />
  else if (backup) page = <BackupPage />
  else if (path === '/settings') page = <SettingsPage />
  else if (path === '/about') page = <AboutPage />
  else
    page = (
      <Card>
        <EmptyState title={t('app.pageNotFound')}>
          <Link to="/" className="text-accent hover:underline">
            {t('app.backToTheOverview')}
          </Link>
        </EmptyState>
      </Card>
    )
  return (
    <PageBoundary path={path}>
      <Suspense fallback={<LoadingState />}>{page}</Suspense>
    </PageBoundary>
  )
}

export function App() {
  const app = <DataProvider>{(mode) => <Shell mode={mode} />}</DataProvider>
  // The demo site has no server to sign in to.
  return DEMO_SITE ? app : <AuthGate>{app}</AuthGate>
}
