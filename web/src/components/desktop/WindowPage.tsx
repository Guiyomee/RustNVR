// A page shown in a window of the desktop (see lib/desktop.ts): the page
// alone, without the menus, following what the desktop asks.

import { useEffect, useRef, useState, type ReactNode } from 'react'
import { useData } from '../../data/DataContext'
import { IN_WINDOW, SPARE_PATH, readMessage, tellDesktop, windowOf, type ToWindow } from '../../lib/desktop'
import { navigate, setOpener, useLocation } from '../../lib/router'
import { hasUnsaved, leave } from '../../lib/unsaved'
import { UnsavedDialog } from '../ui/Unsaved'
import { WhatsNewProvider } from '../whatsnew/WhatsNew'

/** A hidden window keeps its video this long: coming back at once costs nothing. */
const HIDDEN_AFTER_MS = 5_000

/** The address shown, for the handlers below. */
let currentHref = SPARE_PATH

if (IN_WINDOW) {
  tellDesktop({ kind: 'loaded' })
  // A link to another page opens (or brings back) its own window.
  setOpener((to) => {
    if (windowOf(to) === windowOf(currentHref)) return false
    tellDesktop({ kind: 'open', to })
    return true
  })
}

/** Pages made of live pictures: closed while hidden, they come back as they were. */
const isLive = (path: string) => path === '/' || path === '/mur' || path === '/cameras' || path.startsWith('/cameras/')

export function WindowPage({ children }: { children: ReactNode }) {
  const { path, query } = useLocation()
  const { mode, source } = useData()
  const search = query.toString()
  const href = path + (search ? `?${search}` : '')
  currentHref = href
  const [asleep, setAsleep] = useState(false)

  const ready = useRef(false)
  useEffect(() => {
    tellDesktop({ kind: ready.current ? 'moved' : 'ready', href })
    ready.current = true
  }, [href])

  useEffect(() => {
    let timer: number | undefined
    let muted: HTMLVideoElement[] = []
    const onMessage = (e: MessageEvent) => {
      if (e.source !== window.parent) return
      const message = readMessage<ToWindow>(e)
      if (message?.kind === 'go') {
        navigate(message.to, { replace: true })
      } else if (message?.kind === 'close') {
        leave(() => tellDesktop({ kind: 'closed' }))
      } else if (message?.kind === 'shown') {
        window.clearTimeout(timer)
        muted.forEach((v) => (v.muted = false))
        muted = []
        if (message.shown) {
          setAsleep(false)
          return
        }
        muted = [...document.querySelectorAll('video')].filter((v) => !v.muted)
        muted.forEach((v) => (v.muted = true))
        timer = window.setTimeout(() => {
          // Something being typed is never lost: the page stays as it is.
          if (isLive(currentHref.split('?')[0] ?? '/') && !hasUnsaved() && !document.querySelector('dialog[open]')) setAsleep(true)
          else document.querySelectorAll('video').forEach((v) => v.pause())
        }, HIDDEN_AFTER_MS)
      }
    }
    const onPointer = () => tellDesktop({ kind: 'focus' })
    window.addEventListener('message', onMessage)
    window.addEventListener('pointerdown', onPointer, true)
    return () => {
      window.clearTimeout(timer)
      window.removeEventListener('message', onMessage)
      window.removeEventListener('pointerdown', onPointer, true)
    }
  }, [])

  // The bell is on the desktop: what a page has to say goes there.
  useEffect(() => {
    let last = 0
    return source.store.subscribe(() => {
      const list = source.store.getState().notifications
      for (const n of list.filter((x) => x.id > last).reverse()) tellDesktop({ kind: 'notify', level: n.level, message: n.message, camera: n.camera })
      last = Math.max(last, list[0]?.id ?? 0)
    })
  }, [source])

  if (path === SPARE_PATH || asleep) return null
  if (path === '/mur') return <>{children}</>
  const page = (
    <main className="min-h-screen p-4">
      {children}
      <UnsavedDialog />
    </main>
  )
  // « About » lists the releases; the desktop tells the new ones.
  return path === '/about' && mode !== 'demo' ? <WhatsNewProvider quiet>{page}</WhatsNewProvider> : page
}
