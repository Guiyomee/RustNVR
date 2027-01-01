import { ArrowUpRight, ChevronDown, Search } from 'lucide-react'
import { useState } from 'react'
import { t } from '../../lib/i18n'
import { Link } from '../../lib/router'

/** One entry of the list: its name, and other words a search finds it by. */
export interface NavEntry<K extends string> {
  key: K
  label: string
  words: string
}

/** Entries gathered by what they are about. */
export interface NavGroup<K extends string> {
  /** Stable name, for the groups a browser keeps closed. */
  id: string
  title: string
  items: NavEntry<K>[]
}

/** Another page a search also finds (a category that became its own menu). */
export interface NavLink {
  to: string
  label: string
  words: string
}

/** Lower case without accents, so « reseau » finds « Réseau ». */
export function plain(s: string): string {
  return s.toLowerCase().normalize('NFD').replace(/\p{Diacritic}/gu, '')
}

/** The groups this browser keeps closed in a list. */
function storedClosed(key: string): string[] {
  try {
    const v: unknown = JSON.parse(window.localStorage.getItem(key) ?? '[]')
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : []
  } catch {
    return []
  }
}

/**
 * A list of entries in groups that fold (remembered by the browser under
 * `storageKey`), with a search above; a drop-down menu on a phone. Used by
 * the settings page and the settings of a camera. On a wide screen it stays
 * in view while the category scrolls, with its own scroll when taller than
 * the screen. `links`, other pages, show only in the results of a search.
 */
export function GroupedNav<K extends string>({
  groups,
  current,
  onPick,
  label,
  storageKey,
  links = [],
}: {
  groups: NavGroup<K>[]
  current: K
  onPick: (key: K) => void
  label: string
  storageKey: string
  links?: NavLink[]
}) {
  const [query, setQuery] = useState('')
  const [open, setOpen] = useState(false)
  const [closed, setClosed] = useState(() => storedClosed(storageKey))
  const toggle = (id: string) => {
    const next = closed.includes(id) ? closed.filter((c) => c !== id) : [...closed, id]
    try {
      window.localStorage.setItem(storageKey, JSON.stringify(next))
    } catch {
      // Private window: the choice lasts until the page is closed.
    }
    setClosed(next)
  }
  const q = plain(query.trim())
  const shown = groups
    .map((g) => ({ ...g, items: g.items.filter((i) => !q || plain(i.label).includes(q) || plain(i.words).includes(q)) }))
    .filter((g) => g.items.length > 0)
  const found = q ? links.filter((l) => plain(l.label).includes(q) || plain(l.words).includes(q)) : []
  const group = groups.find((g) => g.items.some((i) => i.key === current))
  const entry = group?.items.find((i) => i.key === current)
  return (
    <nav aria-label={label} className="space-y-3 lg:sticky lg:top-24 lg:max-h-[calc(100vh-7rem)] lg:self-start lg:overflow-y-auto lg:pr-1">
      <label className="flex h-10 items-center gap-2 rounded-lg border border-line bg-card px-3 focus-within:border-accent">
        <Search className="size-4 shrink-0 text-muted" aria-hidden />
        <input
          type="search"
          aria-label={t('settings.searchASetting')}
          placeholder={t('settings.searchASetting')}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          className="min-w-0 flex-1 bg-transparent text-sm outline-none placeholder:text-muted"
        />
      </label>
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex h-11 w-full items-center justify-between gap-2 rounded-lg border border-accent bg-card px-3 text-left text-sm lg:hidden"
      >
        <span className="min-w-0 truncate">
          {group && <span className="text-xs text-muted">{group.title} › </span>}
          {entry?.label}
        </span>
        <ChevronDown className={`size-4 shrink-0 transition-transform ${open ? 'rotate-180' : ''}`} aria-hidden />
      </button>
      <div className={`${open || q ? 'block' : 'hidden'} space-y-3 rounded-lg border border-line bg-card p-2 lg:block lg:border-0 lg:bg-transparent lg:p-0`}>
        {shown.length === 0 && found.length === 0 && <p className="px-2 text-sm text-muted">{t('settings.noCategoryMatches', { query: query.trim() })}</p>}
        {shown.map((g, n) => {
          // A search shows every group it finds something in.
          const folded = !q && closed.includes(g.id)
          const holdsCurrent = g.items.some((i) => i.key === current)
          return (
            <div key={g.id} className={n > 0 ? 'border-t border-line pt-3' : undefined}>
              <button
                type="button"
                aria-expanded={!folded}
                onClick={() => toggle(g.id)}
                className={`flex w-full items-center justify-between gap-2 rounded-md px-3 py-1 text-left text-xs font-bold uppercase tracking-wider hover:bg-bg-2 ${folded && holdsCurrent ? 'text-accent' : 'text-fg'}`}
              >
                {g.title}
                <ChevronDown className={`size-4 shrink-0 transition-transform ${folded ? '-rotate-90' : ''}`} aria-hidden />
              </button>
              {!folded && (
                <div className="mt-1 flex flex-col gap-0.5">
                  {g.items.map((i) => (
                    <button
                      key={i.key}
                      type="button"
                      onClick={() => {
                        setOpen(false)
                        if (i.key !== current) onPick(i.key)
                      }}
                      aria-current={i.key === current ? 'true' : undefined}
                      className={`rounded-md px-3 py-1.5 text-left text-sm ${i.key === current ? 'bg-accent/15 font-semibold text-accent' : 'text-muted hover:text-fg'}`}
                    >
                      {i.label}
                    </button>
                  ))}
                </div>
              )}
            </div>
          )
        })}
        {found.length > 0 && (
          <div className={shown.length > 0 ? 'border-t border-line pt-3' : undefined}>
            <p className="px-3 py-1 text-xs font-bold uppercase tracking-wider text-fg">{t('settings.otherPages')}</p>
            <div className="mt-1 flex flex-col gap-0.5">
              {found.map((l) => (
                <Link key={l.to} to={l.to} className="inline-flex items-center gap-1 rounded-md px-3 py-1.5 text-left text-sm text-muted hover:text-fg">
                  {l.label}
                  <ArrowUpRight className="size-3.5 shrink-0" aria-hidden />
                </Link>
              ))}
            </div>
          </div>
        )}
      </div>
    </nav>
  )
}
