// Language of the interface, remembered by the browser.
//
// The code holds no words: every text is a key, `t('settings.backup')`, with
// `{name}` for the values given in a second argument:
// `t('deleteEventsDialog.deleteCount', { count })`. The words are in
// web/src/locales/<code>.json. Only en.json is built into the code: it is the
// reference and gives every text missing from the language in use. The other
// languages, fr.json included, are plain files served next to the interface
// (`lang/<code>.json`, listed in `lang/index.json`, see vite.config.ts) and
// loaded only when chosen. A file placed next to the configuration,
// <config folder>/lang/<code>.json (read by RustNVR, see API_CONTRACT.md),
// wins over the one served with the interface for the texts it has: to try a
// translation without a new version, or to change a few words. Each file
// names its language in itself (`language.name`, « Dansk »), for the
// settings. How to translate: web/src/locales/README.md.
//
// Without a choice saved in this browser, the language of RustNVR is used
// when an administrator chose one (Paramètres → Interface, `web.language`),
// else the first language of the browser that has a file, else English. The language is loaded once,
// before the rest of the interface (main.tsx), and changing it reloads the
// page, so that texts defined outside components (menus, lists) follow too.
// Messages coming from the server (errors, logs) stay in French.

import en from '../locales/en.json'
import { fetchLanguage, fetchLanguages, fetchServedLanguage, fetchServedLanguages } from '../api/languages'
import type { LanguageFile } from '../types/api'

export type Lang = string

/** Every text of the interface (keys of en.json). */
export type MessageKey = keyof typeof en

type Texts = Partial<Record<string, string>>

const KEY = 'rustnvr.lang'
const ENGLISH: Texts = en

function stored(): Lang | null {
  try {
    return window.localStorage.getItem(KEY)
  } catch {
    return null
  }
}

let current: Lang = 'en'
let texts: Texts = {}

const filled = (o: Texts | null | undefined): Texts => Object.fromEntries(Object.entries(o ?? {}).filter(([, v]) => typeof v === 'string' && v.trim() !== ''))

/** Languages with a file, served with the interface or added on the server (code → file), and the language of RustNVR. */
let available: Promise<{ files: Map<Lang, LanguageFile>; server: Lang | null }> | null = null
function languageFiles(): Promise<{ files: Map<Lang, LanguageFile>; server: Lang | null }> {
  available ??= Promise.all([fetchServedLanguages(), fetchLanguages()]).then(([served, added]) => {
    const files = new Map<Lang, LanguageFile>()
    for (const f of [...served, ...added.languages]) {
      const known = files.get(f.code)
      files.set(f.code, { code: f.code, name: f.name?.trim() || known?.name, translated: Math.max(known?.translated ?? 0, f.translated) })
    }
    return { files, server: added.server ?? null }
  })
  return available
}

/** The language of RustNVR itself (`web.language`), `null` when not chosen. */
export async function serverLanguage(): Promise<Lang | null> {
  return (await languageFiles()).server
}

/** The first language of the browser that has a file, else English. */
function browserLanguage(files: Map<Lang, LanguageFile>): Lang {
  const wanted = typeof navigator === 'undefined' ? [] : navigator.languages?.length ? navigator.languages : [navigator.language]
  for (const tag of wanted) {
    const code = tag.toLowerCase()
    const base = code.split('-')[0] ?? code
    if (code === 'en' || base === 'en') return 'en'
    if (files.has(code)) return code
    if (files.has(base)) return base
  }
  return 'en'
}

/** Without a choice in this browser: the language of RustNVR, else the browser's. */
async function defaultLanguage(): Promise<Lang> {
  const { files, server } = await languageFiles()
  return server && (server === 'en' || files.has(server)) ? server : browserLanguage(files)
}

/**
 * Loads the language chosen in this browser: call once, before importing
 * anything that holds texts. A language with no file at all falls back to
 * English.
 */
export async function loadLanguage(): Promise<void> {
  current = stored() ?? (await defaultLanguage())
  if (current !== 'en') {
    const [served, added] = await Promise.all([fetchServedLanguage(current), fetchLanguage(current)])
    if (!served && !added) current = 'en'
    else texts = { ...filled(served), ...filled(added) }
  }
  if (typeof document !== 'undefined') document.documentElement.lang = current
}

/** The language in use. */
export function lang(): Lang {
  return current
}

/** Locale for dates and numbers. */
export function locale(): string {
  if (current === 'fr') return 'fr-FR'
  if (current === 'en') return 'en-GB'
  return current
}

const PLACEHOLDER = /\{([A-Za-z_][A-Za-z0-9_]*)\}/g

/**
 * The text of `key` in the language in use (in English if it has none), its
 * `{name}` replaced by `values[name]` (written like a template literal would,
 * `undefined` included).
 */
export function t(key: MessageKey, values?: Record<string, unknown>): string {
  const text = texts[key] || ENGLISH[key] || key
  if (!values) return text
  return text.replace(PLACEHOLDER, (whole, name: string) => (name in values ? String(values[name]) : whole))
}

/** A language offered in the settings. */
export interface LanguageChoice {
  code: Lang
  /** Its name, in itself (« Dansk »): `language.name` of its file. */
  name: string
  /** Share of the texts translated, 0–99; `null` when complete (English: always). */
  percent: number | null
}

/** The name of a file without `language.name`, from the browser. */
function nameOf(code: string): string {
  try {
    const name = new Intl.DisplayNames([code], { type: 'language' }).of(code)
    return name ? name.charAt(0).toLocaleUpperCase(code) + name.slice(1) : code
  } catch {
    return code
  }
}

/** English, then the languages with a file, by name. */
export async function languageChoices(): Promise<LanguageChoice[]> {
  const total = Object.keys(ENGLISH).length
  const percent = (n: number) => {
    const p = total ? Math.floor((n * 100) / total) : 0
    return p >= 100 ? null : p
  }
  const others = [...(await languageFiles()).files.values()].filter((f) => f.code !== 'en')
  return [
    { code: 'en', name: ENGLISH['language.name'] ?? 'English', percent: null },
    ...others.map((f) => ({ code: f.code, name: f.name || nameOf(f.code), percent: percent(f.translated) })),
  ].sort((a, b) => a.name.localeCompare(b.name))
}

/** Saves the language and reloads the page in it. */
export function setLang(next: Lang) {
  if (next === current) return
  window.localStorage.setItem(KEY, next)
  window.location.reload()
}
