// Changes typed in a form and not saved yet: a form says it has some with
// `useUnsaved`; leaving its page or its category goes through `leave`, which
// asks first. Closing or reloading the tab gets the browser's own question.

import { useEffect, useId } from 'react'

const dirty = new Set<string>()

/** Asks the person whether to leave anyway (set by `UnsavedDialog`). */
let asker: ((proceed: () => void) => void) | null = null

function onBeforeUnload(e: BeforeUnloadEvent) {
  if (dirty.size === 0) return
  e.preventDefault()
  // Older browsers need a value; its text is never shown any more.
  e.returnValue = ''
}

function changed() {
  if (dirty.size > 0) window.addEventListener('beforeunload', onBeforeUnload)
  else window.removeEventListener('beforeunload', onBeforeUnload)
}

/** Marks the calling form as holding unsaved changes while `isDirty`. */
export function useUnsaved(isDirty: boolean): void {
  const id = useId()
  useEffect(() => {
    if (!isDirty) return
    dirty.add(id)
    changed()
    return () => {
      dirty.delete(id)
      changed()
    }
  }, [id, isDirty])
}

/** Whether a form holds unsaved changes. */
export const hasUnsaved = (): boolean => dirty.size > 0

/**
 * Runs `proceed` (leaving the page or the category) at once when nothing is
 * unsaved, else once the person chose to leave without saving.
 */
export function leave(proceed: () => void): void {
  if (dirty.size === 0) {
    proceed()
    return
  }
  const go = () => {
    // The forms left go away with their page; a form that stays (same
    // page) would otherwise ask again.
    dirty.clear()
    changed()
    proceed()
  }
  if (asker) asker(go)
  else go()
}

/** Installs the function that asks the person (one dialog for the app). */
export function setUnsavedAsker(ask: ((proceed: () => void) => void) | null): void {
  asker = ask
}
