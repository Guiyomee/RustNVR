// « Quoi de neuf »: what each release brings, told once to every account
// after an update (see crates/rustnvr-api/src/whats_new.rs).
//
// A small banner at the bottom right sums up the unread releases; « See
// what's new » opens the window, by kind (things to do first, then what is
// new, improved, changed, and the first fixes). A release with something to
// do opens the window at once; one with only fixes is marked seen without a
// word. Opening the window or closing the banner marks the running release
// seen; « Later » only hides the banner (in this browser), and a dot on the
// button of the top bar stays until the window is opened. Every release stays
// in « About ».

import { ChevronDown, ExternalLink, Sparkles, TriangleAlert, X } from 'lucide-react'
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { getWhatsNew, markWhatsNewSeen } from '../../api/endpoints'
import { useLive } from '../../data/DataContext'
import { lang, locale, t } from '../../lib/i18n'
import { Link } from '../../lib/router'
import type { WhatsNew, WhatsNewEntry, WhatsNewKind, WhatsNewRelease } from '../../types/api'
import { Button, IconButton } from '../ui/Button'
import { Card, CardHeader } from '../ui/Card'
import { Modal } from '../ui/Modal'

/** Without an account of the database: the release this browser saw (the key of the former « updated » banner). */
const SEEN_KEY = 'rustnvr.version.seen'
/** The release whose banner was put off with « Later ». */
const LATER_KEY = 'rustnvr.whatsnew.later'
/** Fixes shown before « N more ». */
const FIXES_SHOWN = 3

function stored(key: string): string | null {
  try {
    return window.localStorage.getItem(key)
  } catch {
    return null
  }
}

function store(key: string, value: string) {
  try {
    window.localStorage.setItem(key, value)
  } catch {
    // Private window: told again at the next visit, no harm.
  }
}

/** `2026-12-20` → « 20 décembre 2026 ». */
function formatDay(date: string): string {
  const [y, m, d] = date.split('-').map(Number)
  if (!y || !m || !d) return date
  return new Date(y, m - 1, d).toLocaleDateString(locale(), { day: 'numeric', month: 'long', year: 'numeric' })
}

const count = (releases: WhatsNewRelease[], kinds: WhatsNewKind[]) =>
  releases.reduce((n, r) => n + r.entries.filter((e) => kinds.includes(e.kind)).length, 0)

interface WhatsNewState {
  data: WhatsNew | null
  /** Releases not seen yet, newest first. */
  unread: WhatsNewRelease[]
  /** The banner was put off: only the dot of the top bar stays. */
  later: boolean
  dialogOpen: boolean
  open: () => void
  close: () => void
  /** The banner's ✕: seen without opening the window. */
  dismiss: () => void
  putOff: () => void
}

const Ctx = createContext<WhatsNewState | null>(null)

export function useWhatsNew(): WhatsNewState | null {
  return useContext(Ctx)
}

/** `quiet`: the releases for « About » only, nothing told (a window of the desktop). */
export function WhatsNewProvider({ children, quiet = false }: { children: ReactNode; quiet?: boolean }) {
  // A new version after a reconnection (update from the interface): ask again.
  const version = useLive((s) => s.system?.version ?? null)
  const [data, setData] = useState<WhatsNew | null>(null)
  const [later, setLater] = useState(false)
  const [dialogOpen, setDialogOpen] = useState(false)
  // The release already marked seen from this page: an answer arriving
  // after it (asked before the mark was saved) must not bring it back.
  const seenHere = useRef<string | null>(null)

  useEffect(() => {
    // Asked once the running version is known, not before and after.
    if (!version) return
    let live = true
    getWhatsNew(lang(), stored(SEEN_KEY))
      .then((d) => {
        if (!live) return
        // Without an account of the database, a first visit from this browser has nothing to tell.
        if (!d.tracked && stored(SEEN_KEY) === null) store(SEEN_KEY, d.current)
        setData(seenHere.current === d.current ? { ...d, unread: [] } : d)
        setLater(stored(LATER_KEY) === d.current)
      })
      .catch(() => {
        // An older server or no answer: nothing to show.
      })
    return () => {
      live = false
    }
  }, [version])

  const unread = useMemo(() => (data ? data.releases.filter((r) => data.unread.includes(r.version)) : []), [data])

  const markSeen = useCallback(() => {
    if (!data || seenHere.current === data.current) return
    seenHere.current = data.current
    if (data.tracked) {
      markWhatsNewSeen().catch(() => {
        // Told again at the next visit.
      })
    } else {
      store(SEEN_KEY, data.current)
    }
  }, [data])

  // Only fixes: seen without a word; something to do: the window at once.
  useEffect(() => {
    if (quiet || unread.length === 0 || dialogOpen) return
    if (unread.every((r) => r.entries.every((e) => e.kind === 'fixed'))) {
      markSeen()
      setData((d) => d && { ...d, unread: [] })
    } else if (count(unread, ['action']) > 0) {
      markSeen()
      setDialogOpen(true)
    }
  }, [quiet, unread, dialogOpen, markSeen])

  const value = useMemo<WhatsNewState>(
    () => ({
      data,
      unread,
      later,
      dialogOpen,
      open: () => {
        if (unread.length > 0) markSeen()
        setDialogOpen(true)
      },
      close: () => {
        setDialogOpen(false)
        setData((d) => d && { ...d, unread: [] })
      },
      dismiss: () => {
        markSeen()
        setData((d) => d && { ...d, unread: [] })
      },
      putOff: () => {
        if (data) store(LATER_KEY, data.current)
        setLater(true)
      },
    }),
    [data, unread, later, dialogOpen, markSeen],
  )
  return (
    <Ctx.Provider value={value}>
      {children}
      {!quiet && <WhatsNewBanner />}
      {!quiet && <WhatsNewDialog />}
    </Ctx.Provider>
  )
}

/** Whether a video (or the page) is shown full screen: the banner waits. */
function useFullscreen(): boolean {
  const [full, setFull] = useState(() => document.fullscreenElement !== null)
  useEffect(() => {
    const update = () => setFull(document.fullscreenElement !== null)
    document.addEventListener('fullscreenchange', update)
    return () => document.removeEventListener('fullscreenchange', update)
  }, [])
  return full
}

function Pill({ tone, children }: { tone: string; children: ReactNode }) {
  return <span className={`rounded-full px-2 py-0.5 text-xs ${tone}`}>{children}</span>
}

function WhatsNewBanner() {
  const s = useWhatsNew()
  const fullscreen = useFullscreen()
  if (!s?.data || s.unread.length === 0 || s.later || s.dialogOpen || fullscreen) return null
  const news = count(s.unread, ['new', 'improved', 'changed'])
  const fixes = count(s.unread, ['fixed'])
  const actions = count(s.unread, ['action'])
  const highlight = s.unread.flatMap((r) => r.entries).find((e) => e.kind === 'new' || e.kind === 'improved')
  return (
    <section
      role="status"
      aria-labelledby="whats-new-banner"
      className="card fixed right-4 bottom-20 z-40 w-[calc(100%-2rem)] max-w-sm overflow-hidden shadow-2xl lg:right-6 lg:bottom-6"
    >
      <div className="h-[3px] bg-accent" aria-hidden />
      <div className="space-y-2.5 p-4">
        <div className="flex items-start gap-2">
          <h2 id="whats-new-banner" className="flex-1 text-[15px] font-semibold">
            {t('whatsNew.updatedTo')} <span className="font-mono font-medium">{s.data.current}</span>
          </h2>
          <IconButton label={t('common.close')} icon={<X className="size-4" />} onClick={s.dismiss} className="-mt-1 -mr-1" />
        </div>
        <div className="flex flex-wrap gap-1.5">
          {news > 0 && <Pill tone="bg-accent/14 text-accent">{t('whatsNew.newCount', { count: news })}</Pill>}
          {fixes > 0 && <Pill tone="bg-ok/14 text-ok">{t('whatsNew.fixCount', { count: fixes })}</Pill>}
          {actions > 0 && <Pill tone="bg-warn/16 text-warn">{t('whatsNew.actionCount', { count: actions })}</Pill>}
        </div>
        {highlight && <p className="line-clamp-2 text-sm text-muted">{highlight.text}</p>}
        <div className="flex justify-end gap-2 pt-0.5">
          <Button onClick={s.putOff}>{t('whatsNew.later')}</Button>
          <Button variant="primary" onClick={s.open}>
            {t('whatsNew.seeWhatsNew')}
          </Button>
        </div>
      </div>
    </section>
  )
}

/** The button of the top bar, while something is unread. */
export function WhatsNewButton() {
  const s = useWhatsNew()
  if (!s || s.unread.length === 0) return null
  return (
    <div className="relative">
      <IconButton label={t('whatsNew.unread')} icon={<Sparkles className="size-[18px]" />} onClick={s.open} />
      <span className="pointer-events-none absolute top-0.5 right-0.5 size-2.5 rounded-full border-2 border-bg bg-accent" aria-hidden />
    </div>
  )
}

function EntryText({ entry, onNavigate }: { entry: WhatsNewEntry; onNavigate?: () => void }) {
  if (!entry.link) return <>{entry.text}</>
  return (
    <Link to={entry.link} onClick={onNavigate} className="hover:underline">
      {entry.text}
    </Link>
  )
}

const SECTIONS: { kinds: WhatsNewKind[]; title: () => string; tone: string }[] = [
  { kinds: ['new'], title: () => t('whatsNew.sectionNew'), tone: 'text-accent' },
  { kinds: ['improved'], title: () => t('whatsNew.sectionImproved'), tone: 'text-info' },
  { kinds: ['changed'], title: () => t('whatsNew.sectionChanged'), tone: 'text-info' },
  { kinds: ['fixed'], title: () => t('whatsNew.sectionFixed'), tone: 'text-ok' },
]

/** One release, by kind: things to do first, then the rest. */
export function ReleaseNotes({ release, onNavigate }: { release: WhatsNewRelease; onNavigate?: () => void }) {
  const [allFixes, setAllFixes] = useState(false)
  const actions = release.entries.filter((e) => e.kind === 'action')
  return (
    <div className="space-y-4 text-sm">
      {actions.length > 0 && (
        <section className="rounded-lg border border-warn/45 bg-warn/8 px-3.5 py-3">
          <h3 className="flex items-center gap-2 text-[13px] font-semibold text-warn">
            <TriangleAlert className="size-4" aria-hidden />
            {t('whatsNew.sectionAction')}
          </h3>
          <ul className="mt-1.5 space-y-1 leading-relaxed">
            {actions.map((e, i) => (
              <li key={i}>
                <EntryText entry={e} onNavigate={onNavigate} />
              </li>
            ))}
          </ul>
        </section>
      )}
      {SECTIONS.map(({ kinds, title, tone }) => {
        const entries = release.entries.filter((e) => kinds.includes(e.kind))
        if (entries.length === 0) return null
        const fixes = kinds.includes('fixed')
        const shown = fixes && !allFixes ? entries.slice(0, FIXES_SHOWN) : entries
        return (
          <section key={kinds.join()}>
            <h3 className={`mb-1.5 text-xs font-semibold tracking-wide uppercase ${tone}`}>{title()}</h3>
            <ul className="list-disc space-y-1 pl-4.5 leading-relaxed">
              {shown.map((e, i) => (
                <li key={i}>
                  <EntryText entry={e} onNavigate={onNavigate} />
                </li>
              ))}
            </ul>
            {shown.length < entries.length && (
              <button type="button" className="mt-1 py-1 text-[13px] text-muted hover:text-fg" onClick={() => setAllFixes(true)}>
                {t('whatsNew.moreFixes', { count: entries.length - shown.length })}
              </button>
            )}
          </section>
        )
      })}
    </div>
  )
}

function WhatsNewDialog() {
  const s = useWhatsNew()
  const releases = s?.unread.length ? s.unread : (s?.data?.releases.slice(0, 1) ?? [])
  const [picked, setPicked] = useState<string | null>(null)
  if (!s) return null
  const release = releases.find((r) => r.version === picked) ?? releases[0]
  const close = () => {
    setPicked(null)
    s.close()
  }
  return (
    <Modal
      open={s.dialogOpen && release !== undefined}
      title={t('whatsNew.title')}
      onClose={close}
      wide
      footer={
        release && (
          <>
            <a href={release.url} target="_blank" rel="noreferrer" className="mr-auto inline-flex items-center gap-1 self-center text-sm text-accent hover:underline">
              {t('whatsNew.fullNotes')}
              <ExternalLink className="size-3.5" aria-hidden />
            </a>
            <Button variant="primary" onClick={close}>
              {t('whatsNew.gotIt')}
            </Button>
          </>
        )
      }
    >
      {release && (
        <div className="space-y-4">
          <p className="text-[13px] text-muted">
            {t('whatsNew.releasedOn', { version: release.version, date: formatDay(release.date) })}
          </p>
          {releases.length > 1 && (
            <div className="flex flex-wrap gap-2" role="group" aria-label={t('whatsNew.releases')}>
              {releases.map((r) => (
                <button
                  key={r.version}
                  type="button"
                  aria-pressed={r.version === release.version}
                  onClick={() => setPicked(r.version)}
                  className={`h-8 rounded-full border px-3 font-mono text-xs ${r.version === release.version ? 'border-accent bg-accent/14 text-fg' : 'border-line text-muted hover:text-fg'}`}
                >
                  {r.version}
                </button>
              ))}
            </div>
          )}
          <ReleaseNotes key={release.version} release={release} onNavigate={close} />
        </div>
      )}
    </Modal>
  )
}

/** Every release up to the running one, for « About ». */
export function WhatsNewHistory() {
  const s = useWhatsNew()
  const releases = s?.data?.releases ?? []
  const [open, setOpen] = useState<string | null>(null)
  if (releases.length === 0) return null
  const shown = open ?? releases[0]?.version
  return (
    <Card className="lg:col-span-2">
      <CardHeader title={t('whatsNew.history')} subtitle={t('whatsNew.historySubtitle')} />
      <ul className="divide-y divide-line">
        {releases.map((r) => {
          const expanded = r.version === shown
          return (
            <li key={r.version}>
              <button
                type="button"
                aria-expanded={expanded}
                onClick={() => setOpen(expanded ? '' : r.version)}
                className="flex w-full items-center gap-3 px-4 py-3 text-left hover:bg-line/30"
              >
                <span className="font-mono text-sm">{r.version}</span>
                <span className="text-xs text-muted">{formatDay(r.date)}</span>
                <ChevronDown className={`ml-auto size-4 text-muted transition-transform ${expanded ? 'rotate-180' : ''}`} aria-hidden />
              </button>
              {expanded && (
                <div className="space-y-3 px-4 pb-4">
                  <ReleaseNotes release={r} />
                  <a href={r.url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 text-sm text-accent hover:underline">
                    {t('whatsNew.fullNotes')}
                    <ExternalLink className="size-3.5" aria-hidden />
                  </a>
                </div>
              )}
            </li>
          )
        })}
      </ul>
    </Card>
  )
}
