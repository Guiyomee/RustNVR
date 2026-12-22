// Translation files, read before the interface starts, so this module
// imports nothing that holds texts: the ones served with the interface
// (`lang/<code>.json`, listed in `lang/index.json`, see vite.config.ts) and
// the ones added next to the server configuration
// (`<config folder>/lang/<code>.json`, see API_CONTRACT.md).

import type { Languages } from '../types/api'
import { BASE_PATH, DEMO_SITE } from '../lib/build'

const TIMEOUT_MS = 4000

/** A JSON file at `path` under the interface, or `null` (missing, unreachable, not JSON). */
async function getJson<T>(path: string): Promise<T | null> {
  const controller = new AbortController()
  const timer = window.setTimeout(() => controller.abort(), TIMEOUT_MS)
  try {
    const res = await fetch(`${BASE_PATH}${path}`, { credentials: 'same-origin', signal: controller.signal })
    // A missing file of the interface is answered with its page.
    if (!res.ok || !res.headers.get('content-type')?.includes('json')) return null
    const value: unknown = await res.json()
    return value && typeof value === 'object' && !Array.isArray(value) ? (value as T) : null
  } catch {
    return null
  } finally {
    window.clearTimeout(timer)
  }
}

/** The translation files served with the interface. */
export async function fetchServedLanguages(): Promise<Languages['languages']> {
  return (await getJson<Languages>('/lang/index.json'))?.languages ?? []
}

/** The texts of one of them (key → text), or `null`. */
export function fetchServedLanguage(code: string): Promise<Record<string, string> | null> {
  return getJson<Record<string, string>>(`/lang/${encodeURIComponent(code)}.json`)
}

/**
 * The translation files of the server and its own language (none when it
 * cannot be reached; the public demo has no server).
 */
export async function fetchLanguages(): Promise<Languages> {
  if (DEMO_SITE) return { languages: [], server: null }
  const found = await getJson<Languages>('/api/v1/languages')
  return { languages: found?.languages ?? [], server: found?.server ?? null }
}

/** The texts of one of them (key → text), or `null`. */
export function fetchLanguage(code: string): Promise<Record<string, string> | null> {
  if (DEMO_SITE) return Promise.resolve(null)
  return getJson<Record<string, string>>(`/api/v1/languages/${encodeURIComponent(code)}`)
}
