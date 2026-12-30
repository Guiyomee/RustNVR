// Translation files of the interface (see src/locales/README.md).
//
// The code calls t('area.key', { values }); the words are in
// src/locales/<code>.json. en.json is the reference (every key, the English
// shown when a language has no text for it), the only one built into the
// code; the others are copied as files to dist/lang/ (vite.config.ts).
// fr.json must be complete; the other languages may be partial. Every file
// names its language in itself under language.name (« Dansk »), shown in
// the settings.
//
//   node scripts/i18n.mjs sync    (npm run i18n)
//     Removes the keys the code no longer uses from every file, and the keys
//     en.json does not have from the other files, then sorts them.
//
//   node scripts/i18n.mjs check   (run by npm run build)
//     Fails when a t() call names a key en.json does not have or misses a
//     {value}, when a key of en.json is unused or missing from fr.json, or
//     when a translation is broken (not a string, a {name} the English text
//     does not have, HTML). Prints how much of each language is translated.
//
// Keys homeAssistant.* are the names RustNVR gives Home Assistant, in its own
// language, and notifications.* the messages it sends (Discord, ntfy,
// Telegram): written as "homeAssistant.name" in crates/rustnvr-mqtt/src or
// crates/rustnvr-app/src, which counts as their use. When those folders are
// not there (the interface built alone, in Docker), they are kept as they are.

import { parseAst } from 'rolldown/parseAst'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const SRC = path.join(WEB, 'src')
const LOCALES = path.join(SRC, 'locales')
const REFERENCE = 'en.json'
/** Languages that must have every text. */
const COMPLETE = ['fr.json']
const KEY = /^[a-z][A-Za-z0-9]*(\.[a-z][A-Za-z0-9]*)+$/
const PLACEHOLDER = /\{([A-Za-z_][A-Za-z0-9_]*)\}/g
/** Keys read outside t() calls: the name of each language, for the settings. */
const ALWAYS_USED = ['language.name']
/** Texts the server sends (Home Assistant names, notifications), and where its code names them. */
const SERVER_TEXT = /^(homeAssistant|notifications)\./
const SERVER_SOURCES = ['rustnvr-mqtt', 'rustnvr-app'].map((c) => path.resolve(WEB, '..', 'crates', c, 'src'))

/** The homeAssistant.* and notifications.* keys the server uses: key → where; null without its code. */
function serverKeys() {
  if (!SERVER_SOURCES.every((dir) => fs.existsSync(dir))) return null
  const found = new Map()
  const visit = (dir) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const p = path.join(dir, e.name)
      if (e.isDirectory()) visit(p)
      else if (e.name.endsWith('.rs')) {
        const src = fs.readFileSync(p, 'utf8')
        for (const m of src.matchAll(/"((?:homeAssistant|notifications)\.[A-Za-z0-9]+)"/g)) {
          if (!found.has(m[1])) found.set(m[1], `${path.relative(WEB, p).replace(/\\/g, '/')}:${src.slice(0, m.index).split('\n').length}`)
        }
      }
    }
  }
  SERVER_SOURCES.forEach(visit)
  return found
}

/** Keys used outside the t() calls of the interface. */
function otherKeys(en) {
  const server = serverKeys()
  return [...ALWAYS_USED, ...(server ? server.keys() : Object.keys(en).filter((k) => SERVER_TEXT.test(k)))]
}

const placeholders = (s) => new Set([...s.matchAll(PLACEHOLDER)].map((m) => m[1]))
const rel = (file) => path.relative(WEB, file).replace(/\\/g, '/')

function sources(dir = SRC, out = []) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name)
    if (e.isDirectory()) {
      if (p !== LOCALES) sources(p, out)
    } else if (/\.tsx?$/.test(e.name) && !e.name.endsWith('.d.ts')) out.push(p)
  }
  return out
}

function readJson(file) {
  try {
    const value = JSON.parse(fs.readFileSync(file, 'utf8'))
    if (typeof value !== 'object' || value === null || Array.isArray(value)) return { error: 'must be one object { "key": "text" }' }
    return { value }
  } catch (e) {
    return { error: `not valid JSON (${e.message})` }
  }
}

const languageFiles = () => fs.readdirSync(LOCALES).filter((f) => f.endsWith('.json')).sort()
/** Order of the keys in the files: the name of the language first (seen at once by a translator), then by name. */
const FIRST = 'language.name'
const keyOrder = (a, b) => (a === FIRST ? -1 : b === FIRST ? 1 : a < b ? -1 : a > b ? 1 : 0)
const write = (file, obj) => fs.writeFileSync(file, `${JSON.stringify(Object.fromEntries(Object.keys(obj).sort(keyOrder).map((k) => [k, obj[k]])), null, 2)}\n`)

/** The t() calls of the code: key → where, values given. */
function calls() {
  const found = []
  const problems = []
  for (const file of sources()) {
    const src = fs.readFileSync(file, 'utf8')
    const where = (node) => `${rel(file)}:${src.slice(0, node.start).split('\n').length}`
    const visit = (node) => {
      if (!node || typeof node !== 'object') return
      if (Array.isArray(node)) {
        for (const n of node) visit(n)
        return
      }
      if (node.type === 'CallExpression' && node.callee.type === 'Identifier' && node.callee.name === 't') {
        const [key, values, ...rest] = node.arguments
        if (key?.type !== 'Literal' || typeof key.value !== 'string' || rest.length) {
          problems.push(`${where(node)}: t() takes a key written as a plain string, then { values }`)
        } else if (values && values.type !== 'ObjectExpression') {
          problems.push(`${where(node)}: the values of t() must be written { name: value }`)
        } else {
          const given = values ? values.properties.map((p) => (p.type === 'Property' && !p.computed ? (p.key.name ?? p.key.value) : null)) : null
          found.push({ key: key.value, given, where: where(node) })
        }
      }
      for (const k in node) if (k !== 'type') visit(node[k])
    }
    visit(parseAst(src, { lang: file.endsWith('x') ? 'tsx' : 'ts' }))
  }
  return { found, problems }
}

function sync() {
  const { found, problems } = calls()
  const ref = readJson(path.join(LOCALES, REFERENCE))
  if (ref.error) throw new Error(`${REFERENCE}: ${ref.error}`)
  const used = new Set([...found.map((c) => c.key), ...otherKeys(ref.value)])
  const keys = new Set(Object.keys(ref.value).filter((k) => used.has(k)))
  for (const name of languageFiles()) {
    const { value, error } = readJson(path.join(LOCALES, name))
    if (error) {
      console.error(`${name}: ${error}, left as is`)
      continue
    }
    write(path.join(LOCALES, name), Object.fromEntries(Object.entries(value).filter(([k]) => keys.has(k))))
  }
  for (const p of problems) console.error(p)
  for (const k of used) if (!(k in ref.value)) console.error(`${k}: used by the code but missing from ${REFERENCE}`)
  console.log(`${keys.size} texts; ${languageFiles().length} files sorted.`)
}

function check() {
  const { found, problems } = calls()
  const ref = readJson(path.join(LOCALES, REFERENCE))
  if (ref.error) {
    console.error(`src/locales/${REFERENCE}: ${ref.error}`)
    process.exit(1)
  }
  const en = ref.value
  const files = Object.fromEntries(languageFiles().filter((n) => n !== REFERENCE).map((n) => [n, readJson(path.join(LOCALES, n))]))
  const fr = files['fr.json']?.value ?? {}
  const used = new Set(otherKeys(en))
  for (const [key, where] of serverKeys() ?? []) if (!(key in en)) problems.push(`${where}: key ${key} is not in src/locales/${REFERENCE}`)
  for (const c of found) {
    used.add(c.key)
    if (!(c.key in en)) {
      problems.push(`${c.where}: key ${c.key} is not in src/locales/${REFERENCE}`)
      continue
    }
    if (!c.given) continue // without values, braces are plain text
    const needed = placeholders(en[c.key])
    const known = new Set([...needed, ...placeholders(typeof fr[c.key] === 'string' ? fr[c.key] : '')])
    for (const name of needed) if (!c.given.includes(name)) problems.push(`${c.where}: {${name}} of ${c.key} has no value`)
    for (const name of c.given) if (name !== null && !known.has(name)) problems.push(`${c.where}: value ${name} is used by no text of ${c.key}`)
  }
  const total = Object.keys(en).length
  for (const [k, v] of Object.entries(en)) {
    if (!KEY.test(k)) problems.push(`src/locales/${REFERENCE}: key ${JSON.stringify(k)} must be written area.name (letters and digits)`)
    if (typeof v !== 'string' || !v.trim()) problems.push(`src/locales/${REFERENCE}: ${k} has no text`)
    if (!used.has(k)) problems.push(`src/locales/${REFERENCE}: ${k} is used nowhere — run \`npm run i18n\` in web/`)
  }
  const report = []
  for (const [name, { value, error }] of Object.entries(files)) {
    if (error) {
      problems.push(`src/locales/${name}: ${error}`)
      continue
    }
    let done = 0
    for (const [k, tr] of Object.entries(value)) {
      if (!(k in en)) {
        problems.push(`src/locales/${name}: ${k} is not in ${REFERENCE} — run \`npm run i18n\` in web/`)
        continue
      }
      if (typeof tr !== 'string') {
        problems.push(`src/locales/${name}: ${k} is not a string`)
        continue
      }
      if (!tr.trim()) continue
      done++
      const allowed = placeholders(en[k])
      for (const p of placeholders(tr)) if (!allowed.has(p)) problems.push(`src/locales/${name}: {${p}} is not in the English text of ${k}`)
      if (/<[A-Za-z/!]/.test(tr) && !/<[A-Za-z/!]/.test(en[k])) problems.push(`src/locales/${name}: no HTML in translations (${k})`)
    }
    if (COMPLETE.includes(name)) for (const k of Object.keys(en)) if (typeof value[k] !== 'string' || !value[k].trim()) problems.push(`src/locales/${name}: ${k} has no text (this language must be complete)`)
    report.push(`${name.replace(/\.json$/, '')}: ${done} / ${total} (${total ? Math.floor((done * 100) / total) : 0} %)`)
  }
  for (const line of report) console.log(`translations ${line}`)
  if (problems.length) {
    for (const p of problems) console.error(p)
    process.exit(1)
  }
}

const command = process.argv[2]
if (command === 'sync') sync()
else if (command === 'check') check()
else {
  console.error('usage: node scripts/i18n.mjs sync|check')
  process.exit(2)
}
