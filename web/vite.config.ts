import { defineConfig, type Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'

// Node global, typed locally to avoid depending on @types/node.
declare const process: { env: Record<string, string | undefined> }

// node:fs, loaded by name and typed locally (no @types/node).
interface NodeFs {
  rmSync(path: string, options: { recursive: boolean; force: boolean }): void
  copyFileSync(from: string, to: string): void
  readdirSync(path: string): string[]
  readFileSync(path: string, encoding: 'utf8'): string
}
const nodeFs = (): Promise<NodeFs> => import(/* @vite-ignore */ ['node', 'fs'].join(':')) as Promise<NodeFs>

/** The interface served by RustNVR has no demo: its pictures are left out. */
const withoutDemoPictures: Plugin = {
  name: 'rustnvr-without-demo-pictures',
  apply: 'build',
  async closeBundle() {
    ;(await nodeFs()).rmSync('dist/demo', { recursive: true, force: true })
  },
}

/** GitHub Pages answers unknown paths with 404.html: the interface again. */
const pagesFallback: Plugin = {
  name: 'rustnvr-pages-fallback',
  apply: 'build',
  async closeBundle() {
    ;(await nodeFs()).copyFileSync('dist-demo/index.html', 'dist-demo/404.html')
  },
}

// In development the interface runs on Vite's server and forwards API and
// WebSocket calls to a running `rustnvr` (default http://127.0.0.1:8080).
// In production, `npm run build` writes static files to `dist/`, served by RustNVR.
const backend = process.env.RUSTNVR_URL ?? 'http://127.0.0.1:8080'

// `--mode demo` (npm run build:demo, npm run dev:demo): the public demo,
// fictional data only, under /RustNVR/ (GitHub Pages; RUSTNVR_DEMO_BASE to
// change it), written to dist-demo/.
interface LanguageFile {
  code: string
  name?: string
  translated: number
  source: string
}

/** The translation files other than en.json (built into the code). */
async function languageFiles(): Promise<LanguageFile[]> {
  const fs = await nodeFs()
  return fs
    .readdirSync('src/locales')
    .filter((f) => /^[a-z]{2,3}(-[a-z0-9]{2,8})?\.json$/.test(f) && f !== 'en.json')
    .sort()
    .map((f) => {
      const source = fs.readFileSync(`src/locales/${f}`, 'utf8')
      const texts = JSON.parse(source) as Record<string, unknown>
      const name = texts['language.name']
      return {
        code: f.slice(0, -'.json'.length),
        name: typeof name === 'string' && name.trim() ? name.trim() : undefined,
        translated: Object.values(texts).filter((v) => typeof v === 'string' && v.trim()).length,
        source,
      }
    })
}

const languageIndex = (files: LanguageFile[]) => JSON.stringify({ languages: files.map(({ code, name, translated }) => ({ code, name, translated })) })

/**
 * Only English is built into the code: the other languages are plain files,
 * `lang/<code>.json`, listed with their name and number of texts in
 * `lang/index.json` (read by src/lib/i18n.ts). In development Vite serves
 * them from src/locales/.
 */
const translationFiles: Plugin = {
  name: 'rustnvr-translation-files',
  async generateBundle() {
    const files = await languageFiles()
    for (const f of files) this.emitFile({ type: 'asset', fileName: `lang/${f.code}.json`, source: f.source })
    this.emitFile({ type: 'asset', fileName: 'lang/index.json', source: languageIndex(files) })
  },
  configureServer(server) {
    server.middlewares.use((req, res, next) => {
      const wanted = /\/lang\/([a-z0-9-]+)\.json(?:\?.*)?$/.exec((req as { url?: string }).url ?? '')?.[1]
      if (!wanted) return next()
      void languageFiles().then((files) => {
        const body = wanted === 'index' ? languageIndex(files) : files.find((f) => f.code === wanted)?.source
        if (body === undefined) return next()
        res.setHeader('Content-Type', 'application/json; charset=utf-8')
        res.end(body)
      }, next)
    })
  },
}

export default defineConfig(({ mode }) => {
  const demo = mode === 'demo'
  return {
    // Served by RustNVR: relative addresses, made absolute by the server in
    // index.html (with the Home Assistant ingress prefix, if any); the code
    // loads its parts relative to itself.
    base: demo ? (process.env.RUSTNVR_DEMO_BASE ?? '/RustNVR/') : './',
    define: {
      'import.meta.env.VITE_DEMO_SITE': JSON.stringify(demo ? '1' : ''),
    },
    plugins: [react(), tailwindcss(), translationFiles, demo ? pagesFallback : withoutDemoPictures],
    server: {
      proxy: demo ? undefined : {
        '/api': { target: backend, changeOrigin: false, ws: true },
      },
    },
    build: {
      outDir: demo ? 'dist-demo' : 'dist',
      sourcemap: false,
      chunkSizeWarningLimit: 300,
    },
  }
})
